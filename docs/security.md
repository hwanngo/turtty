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
- Sessions end after 12 hours without use, and always after 7 days. Cookies are `HttpOnly`, `Secure` and `SameSite=Strict`; the database stores only hashes.
- Inviting, adding devices, pairing, and removing machines, passkeys or people require a passkey check from the last five minutes.
- Codes are random, work once, expire, and are stored hashed. They travel in the part of a link that browsers do not send to servers. After repeated wrong codes an address has to wait. Behind a proxy, the direct hub sees one address and everyone shares the allowance.

## Machines

- Each machine has its own Ed25519 key per hub, created on the machine and never sent. The hub holds the public half.
- To connect, a machine signs a fresh challenge that names the hub and the machine, so neither can be replayed elsewhere.
- Key files must be private to their owner, or the service refuses them.
- Plain `http://` hubs are refused, except on the same machine.

## Access

- The hub decides the role; a browser cannot claim one. Every message is checked against it, and the machine checks again.
- Removing someone closes their connections immediately. In addition, each open connection is checked against the database every minute while in use.
- Requests that change something must come from the hub's own page.

## The page

Any script on the page could type into a shell. The content security policy therefore allows only the hub's own files, and nothing may frame the page. Output from programs is treated as hostile: only `http` and `https` links open, programs cannot read the clipboard, and writing to it needs a click.

## Records

Settings → Activity lists sign-ins, invitations, access and removals for 90 days. It never contains terminal contents. Repeated connections by the same person to the same machine are recorded once an hour.

## Report a problem

Please report vulnerabilities privately to the maintainers rather than in a public issue.
