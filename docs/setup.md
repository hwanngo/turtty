# Setup

One hub serves many machines. Set up the hub first, create your account, then add machines.

## 1. The hub

Passkeys are bound to the hub's address. Pick a name you will keep: after a change, everyone has to register again.

### On Cloudflare

```sh
just setup
cd crates/hub-worker && pnpm exec wrangler login && cd ../..
just cloudflare-setup
```

This creates a D1 database and a Worker, stores a random setup code as the secret `SETUP_CODE`, and prints the code. Open `https://<your worker>/#/join/<code>` and create the owner account.

To use your own domain, set `PUBLIC_URL` in `crates/hub-worker/wrangler.toml` and add a [custom domain](https://developers.cloudflare.com/workers/configuration/routing/custom-domains/) before you create the account.

`wrangler.toml` now contains your database ID. It is not a secret, but it is specific to you.

### Direct, with Tailscale

Let Tailscale provide the HTTPS certificate and pass requests on to the hub:

```sh
just install-service serve --public-url https://studio.your-tailnet.ts.net
tailscale serve --bg 7681
```

The hub listens on `127.0.0.1:7681` and also offers this machine's own sessions. Since nobody is watching a service start, it saves the link for creating the owner account in a private file:

```sh
cat ~/.local/share/tmux-browser/setup-link
```

### Direct, with your own certificate

For ZeroTier or any other private network, use a DNS name that points at the machine and a certificate for it:

```sh
just install-service serve --public-url https://hub.example.com:7681 \
    --listen 0.0.0.0:7681 --tls-cert /path/fullchain.pem --tls-key /path/privkey.pem
```

A renewed certificate is picked up within a minute. Browsers offer passkeys only on trusted HTTPS pages with a host name, so a bare IP address or an untrusted certificate does not work. The only exception is `http://localhost`.

### Direct, in a container

The image contains only the hub. Machines run the service themselves.

```sh
just docker
docker run -d --name tmux-browser -p 127.0.0.1:7681:7681 -v tmux-browser:/data \
    -e TMUX_BROWSER_PUBLIC_URL=https://hub.example.com tmux-browser
docker exec tmux-browser tmux-browser setup-code
```

It speaks plain HTTP and expects a proxy that provides HTTPS and passes WebSockets through. `GET /healthz` reports whether it is up.

## 2. Machines

In the web app choose **Add a machine**. On the machine, run the command it shows, then start the service:

```sh
tmux-browser pair https://hub.example.com <code>
just install-service agent
```

Run the service as the user whose sessions you want to reach. It refuses to run as root, because every operator would then be root.

A machine can be paired with several hubs. Each gets its own key in `~/.config/tmux-browser/hubs/`. Restart the service after pairing or unpairing. `tmux-browser status` shows what is configured.

On Linux, user services stop when you log out unless you run `loginctl enable-linger` once.

## 3. People

| To | Go to |
| --- | --- |
| Use another device yourself | Settings → Add a device |
| Share one machine | The machine's page → Share |
| Give someone an account without access to your machines | Settings → Invite someone (hub owner only) |

Links work once. Device links last 10 minutes, invitations 3 days.

## Upgrade

- **Direct hub or machine:** pull the new version and repeat `just install-service ...` with the same arguments. Sessions keep running, and browsers reconnect by themselves. Before it changes the database format, the hub writes a copy next to `hub.sqlite`.
- **Cloudflare:** `just deploy`.

Upgrade the hub before the machines.

## Back up

- **Direct:** `sqlite3 ~/.local/share/tmux-browser/hub.sqlite ".backup backup.sqlite"` is safe while the hub runs. Do not copy the file on its own.
- **Cloudflare:** D1 keeps a history you can restore with `wrangler d1 time-travel`.

The database holds accounts, public keys and hashed secrets, but no terminal contents.

## If you lose your passkey

- **Another device is still signed in:** use Settings → Add a device there.
- **Direct:** run `tmux-browser setup-code` on the hub's machine, as the user running it.
- **Cloudflare:** choose a new code of at least 20 letters or digits, store it with `pnpm exec wrangler secret put SETUP_CODE`, and open `https://<your worker>/#/join/<code>`.

Both add a passkey to the owner's account and sign out all of the owner's browsers. Afterwards, remove passkeys you do not recognise in the settings.

## Troubleshooting

| Symptom | Cause |
| --- | --- |
| "Passkey" button fails at once | The page is not at the exact address given as `--public-url` or `PUBLIC_URL` |
| Machine stays offline | Look at the service's log. `authentication failed` means it was removed from the hub: `tmux-browser unpair <hub>`, then pair again |
| `another tmux-browser process is already serving` | The service is already running |
| Session list is empty | The service runs as another user, or your tmux uses a custom socket: see [`socket_name`](compatibility.md#tmux) |
| Boxes instead of icons in the prompt | Install a Nerd Font on the device you are browsing from |

Set `TMUX_BROWSER_LOG=debug` for more detail.
