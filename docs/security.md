# Security

Whoever controls a terminal controls the account it runs as. This page says what protects yours, and what you trust.

## What you trust

- **The hub.** It relays terminal traffic over TLS but can read it, and a hub that has been taken over can type into your sessions. There is no end-to-end encryption. With the Cloudflare hub, this includes Cloudflare.
- **The passkeys of everyone with access,** and the devices that hold them.
- **Operators.** Operator means shell access as the user running the service. Removing an operator disconnects them, but programs they left behind keep running. Check the machine if you no longer trust them.
- **Viewers** to see everything displayed, including secrets.

To limit what a hub can ever do on a machine, set [`max_role = "viewer"`](compatibility.md) there. The machine enforces it.

## Accounts

- Sign-in is by passkey with user verification. There are no passwords to steal or phish.
- Sessions end after 12 hours without use, and always after 7 days. An open terminal counts as use, even if nobody touches it: a tab left open stays signed in for up to 7 days. Cookies are `HttpOnly`, `Secure` and `SameSite=Strict`; the database stores only hashes.
- On `http://localhost`, browsers send the sign-in cookie to every other server on that `localhost` too. Use it only to try turtty, and only on a computer whose users and programs you trust.
- The passkey check for a sensitive change accepts only passkeys of the person who is signed in.
- Inviting, adding devices, pairing, changing roles, and removing machines, passkeys or people require a passkey check from the last five minutes. Leaving a machine that was shared with you does not.
- Codes are random, work once, expire, and are stored hashed. They travel in the part of a link that browsers do not send to servers. An invitation can be cancelled until somebody accepts it, on the machine's page or in Settings → People. Signing out everywhere or removing a passkey voids all your unused codes and invitations. Recovering the owner account also voids all other setup codes.
- After 10 wrong codes or 60 sign-ins within a minute, an address has to wait. Behind a proxy, the direct hub sees one address and everyone shares the allowance, unless you [tell it where the proxy writes the client's address](setup.md#behind-a-proxy).

## Machines

- Each machine has its own Ed25519 key per hub, created on the machine and never sent. The hub holds the public half.
- To connect, a machine signs a fresh challenge that names the hub and the machine, so neither can be replayed elsewhere.
- While `turtty pair` runs, other users of the same machine can see its code in the list of processes. It works once; if pairing refuses a fresh code, look in the web app for a machine you do not know.
- Key files must be private to their owner, or the service refuses them.
- Plain `http://` hubs are refused, except on the same machine.

## Access

- The hub decides the role; a browser cannot claim one. Every message is checked against it, and the machine checks again.
- Removing someone closes their connections immediately. In addition, each open connection is checked against the database about every minute while the machine is online.
- One person can have 32 connections to a machine, of 100 in total. If they send faster than the machine reads, their own connection is closed, not the machine's.
- Requests that change something must come from the hub's own page.
- Only operators can send files, read scrollback, switch windows and rename sessions. They could do all of it by typing. A file is stored in a folder and under a name that the machine chooses, never replaces another and is never run; `[uploads] enabled = false` turns this off.
- Saved commands are visible to their owner only, but the hub can read and change them, as it can everything that is typed.

## Notifications

They pass through the push service of the browser's maker: Apple, Google, Microsoft or Mozilla. The contents, which are the names of the session and the machine and the words given to `turtty notify`, are encrypted for the browser, so the service cannot read them. It does learn that your hub sent something to your device, and when.

- The hub sends only to those four, whatever address a browser gives it.
- Whether you may still see the machine is checked again for every notification.
- A device keeps getting them after its sign-in has expired, since they are most useful then. Signing out, signing out everywhere, and removing the passkey it signed in with all end them.
- A machine decides what its sessions are called and what `turtty notify` says, so it can put any text into a notification. The title always ends with the name you gave the machine.
- Any program that can use your tmux can call `turtty notify`, as it could ring the bell.
- A lost phone can show names on its lock screen until you do one of these.

## Strangers

Anyone who can reach the hub can open connections to it, so the direct hub limits what they cost:

- A connection that asks for nothing is closed after 10 seconds, or 30 seconds after its last request. A request has 30 seconds to arrive.
- Whoever takes nothing of an answer or of terminal output for 30 seconds is disconnected.
- One address can have 256 connections. This limit does not apply behind a proxy, where everyone shares an address: set one there if the hub is public.
- Of the connections that claim to be a machine without having proved it, a hub keeps 100 per machine and 10 per address. The oldest makes room.

On Cloudflare, the first three are up to its network.

## Backups of the hub

A copy of the database lets nobody sign in or reach a terminal: codes and sessions are stored as hashes, and passkeys and machine keys as their public halves. It does show names, machines, activity and saved commands, and it holds the keys for notifications, so whoever has it can send notifications to your devices. Keep it private.

## The page

Any script on the page could type into a shell. The content security policy therefore allows only the hub's own files, and nothing may frame the page. Output from programs is treated as hostile: only `http` and `https` links open, programs cannot read the clipboard, and writing to it needs a click.

## Records

Settings → Activity lists the latest 200 entries, for up to 90 days: sign-ins, invitations, access and removals. When somebody's role on a machine is changed or removed, the entry names them and whoever did it. It never contains terminal contents. Repeated connections by the same person to the same machine are recorded once an hour.

## Report a problem

See [SECURITY.md](../SECURITY.md).
