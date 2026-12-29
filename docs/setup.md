# Setup

One hub serves many machines. Set up the hub first, create your account, then add machines.

```text
 browser ── HTTPS ──▶ hub ◀── HTTPS ── turtty agent + tmux   (laptop)
                          ◀── HTTPS ── turtty agent + tmux   (server)
```

Browsers and machines both connect to the hub. A machine only connects outward: it needs no public address, no open port and no DNS record, and may be behind NAT. Only the hub needs a name.

The hub machine and every machine you want to reach need the `turtty` program. The Cloudflare hub and the container do not. Choose one way:

- **Homebrew**, on macOS or Linux: `brew install hwanngo/tap/turtty`. On Intel Macs, Homebrew has no ready-made tmux and compiles it, which can take most of an hour. If you already have tmux, an archive is faster.
- **An archive** from the [releases](https://github.com/hwanngo/turtty/releases): put `turtty` in a folder on your `PATH`, and install tmux 3.2 or later. On macOS, download it with `curl -LO`: files downloaded with a browser are blocked, because turtty is not signed by Apple. `gh attestation verify <archive> --repo hwanngo/turtty` proves that GitHub built it from this repository.
- **The source:** `just install` puts it in `~/.local/bin`. The [README](../README.md#develop) lists what that needs.

On Windows, the program may work inside [WSL2](compatibility.md#windows), which nobody has tested yet.

## 1. The hub

Passkeys are bound to the hub's address. Pick a name you will keep: after a change, everyone has to register again, and every machine has to be paired again. On each, run `turtty unpair <old address>` first, then remove its old entry in the web app.

| You want | Choose |
| --- | --- |
| To reach your machines from anywhere, with no server of your own | [Cloudflare](#on-cloudflare) |
| To stay on a private network | [Direct, with Tailscale](#direct-with-tailscale) or [your own certificate](#direct-with-your-own-certificate) |
| To run the hub on a server that already has a proxy | [Direct, in a container](#direct-in-a-container) |
| To run the hub at home and reach it from anywhere | [Direct, with Cloudflare Tunnel](#direct-with-cloudflare-tunnel) |

A direct hub can be reached only while its machine is on. On the other hand, the accounts stay on that machine.

### On Cloudflare

The hub runs entirely in your Cloudflare account. The Workers Free plan includes everything it uses, within [daily limits](https://developers.cloudflare.com/durable-objects/platform/pricing/).

You deploy it once, from any computer with git, [rustup](https://rustup.rs), Node.js 24 or later, pnpm and [just](https://just.systems). It does not have to be one of the machines you want to reach.

1. Get the source, and sign in to Cloudflare. `wrangler login` opens a browser:

   ```sh
   git clone https://github.com/hwanngo/turtty && cd turtty
   just setup
   (cd crates/hub-worker && pnpm exec wrangler login)
   ```

2. Decide on the address. Without further settings it is `https://turtty.<your subdomain>.workers.dev`. For a domain of your own, which has to be active in the same Cloudflare account, change `crates/hub-worker/wrangler.toml` now. Remove the `#` before `[vars]` and `PUBLIC_URL`, and add a route:

   ```toml
   [vars]
   PUBLIC_URL = "https://terminal.example.com"

   [[routes]]
   pattern = "terminal.example.com"
   custom_domain = true
   ```

   The domain belongs to the Worker, not to a machine. Cloudflare [creates the DNS record and the certificate](https://developers.cloudflare.com/workers/configuration/routing/custom-domains/). If the name already has a CNAME record, delete that first.

3. Deploy:

   ```sh
   just cloudflare-setup
   ```

   This creates a D1 database and stops to ask for its ID: copy the `database_id` it has just shown. Then it creates the Worker, stores a random setup code as the secret `SETUP_CODE`, and prints the code. The first time, it also compiles the build tool, which takes a few minutes.

4. Open `https://<your hub>/#/join/<code>` and create the owner account.

`wrangler.toml` now contains your database ID. It is not a secret, but it is specific to you. Keep the file: upgrades need it.

### Direct, with Tailscale

Let Tailscale provide the HTTPS certificate and pass requests on to the hub:

```sh
turtty service install serve --public-url https://studio.your-tailnet.ts.net
tailscale serve --bg 7681
```

The hub listens on `127.0.0.1:7681` and also offers this machine's own sessions. Since nobody is watching a service start, it saves the link for creating the owner account in a private file:

```sh
cat ~/.local/share/turtty/setup-link    # works once, for an hour
```

After that hour, `turtty setup-code` prints a new code. The file is deleted once the account exists. If you tried turtty on `localhost` before, there is an account already and no file: `turtty setup-code` gives you a way in under the new address.

### Direct, with your own certificate

For ZeroTier or any other private network, use a DNS name that points at the machine and a certificate for it:

```sh
turtty service install serve --public-url https://hub.example.com:7681 \
    --listen 0.0.0.0:7681 --tls-cert /path/fullchain.pem --tls-key /path/privkey.pem
```

A renewed certificate is picked up within a minute. Browsers offer passkeys only on trusted HTTPS pages with a host name, so a bare IP address or an untrusted certificate does not work. The only exception is `http://localhost`.

### Direct, in a container

The image contains only the hub. Machines run the service themselves.

```sh
docker run -d --name turtty --restart unless-stopped -p 127.0.0.1:7681:7681 -v turtty:/data \
    -e TURTTY_PUBLIC_URL=https://hub.example.com ghcr.io/hwanngo/turtty:latest
docker exec turtty turtty setup-code
```

`just docker` builds the image from the source instead. It speaks plain HTTP and expects a proxy that provides HTTPS and passes WebSockets through. `GET /healthz` reports whether it is up.

### Direct, with Cloudflare Tunnel

[Cloudflare Tunnel](https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/) gives a hub at home a public address without an open port. You need a domain in your Cloudflare account, and `cloudflared` on the hub machine. Cloudflare can then read the traffic, as with the Cloudflare hub.

```sh
turtty service install serve --public-url https://hub.example.com \
    --behind-proxy --client-address-header CF-Connecting-IP
cloudflared tunnel login
cloudflared tunnel create turtty
cloudflared tunnel route dns turtty hub.example.com
```

Write `~/.cloudflared/config.yml`, with the ID that `create` has shown:

```yaml
tunnel: <tunnel ID>
credentials-file: /home/you/.cloudflared/<tunnel ID>.json
ingress:
  - hostname: hub.example.com
    service: http://localhost:7681
  - service: http_status:404
```

Then start it with `cloudflared tunnel run turtty`, or [as a service](https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/do-more-with-tunnels/local-management/as-a-service/). The link for the owner account is in the same file as [with Tailscale](#direct-with-tailscale).

For a hub in a container, set `TURTTY_CLIENT_ADDRESS_HEADER=CF-Connecting-IP` instead of the first command.

### Behind a proxy

A hub that listens beyond `127.0.0.1` without a certificate needs `--behind-proxy`, which the image sets. It then sees one address for everyone, so all share [the limits against guessing](security.md#accounts). To give everyone limits of their own, name the header in which the proxy passes on the client's address:

```sh
turtty serve --public-url https://hub.example.com --behind-proxy --client-address-header X-Forwarded-For
```

In a container, set `TURTTY_CLIENT_ADDRESS_HEADER=X-Forwarded-For`. The hub takes the last address in the header, which is the one the nearest proxy added. If there is none, everyone shares the limits again.

**Only set this if the proxy writes the header on every request, and nobody can reach the hub without the proxy.** Otherwise anyone can claim a new address for each guess.

## 2. Machines

In the web app choose **Add a machine**. On the machine, run the command it shows, then start the service:

```sh
turtty pair https://hub.example.com <code>
turtty service install agent
```

Run the service as the user whose sessions you want to reach. It refuses to run as root, because every operator would then be root.

A machine can be paired with several hubs. Each gets its own key in `~/.config/turtty/hubs/`. Run `turtty service restart` after pairing or unpairing.

On a machine that runs a hub, do not install `agent` as well: there is one service, and `serve` also connects to every other hub the machine is paired with, unless it was given `--hub-only`. `turtty service install agent` therefore refuses to replace a service that runs a hub, unless you add `--replace`.

`turtty status` shows what is configured, and whether tmux can be used.

`turtty service install` uses launchd on macOS and systemd on Linux. It can be repeated to change the options, and takes `HOME`, `PATH`, `LANG`, `TURTTY_LOG`, `TMUX_TMPDIR` and `XDG_CONFIG_HOME` from the shell it runs in. Without either, start `turtty agent` or `turtty serve` in your own way.

On Linux, user services stop when you log out unless you run `loginctl enable-linger` once.

### Containers

To work in a container on a machine that is already paired, nothing has to be installed in it. Open a session on the machine and run `docker exec -it <container> sh` there.

To make a container a machine of its own, it needs tmux, `turtty` from a Linux archive, and a user other than root. As that user, run `turtty pair` once, then `turtty agent` as a process of the container, since there is no systemd to install a service with. Keep `~/.config/turtty` in a volume: it holds the machine's key. Sessions end when the container stops. The `ghcr.io/hwanngo/turtty` image is only for hubs.

## 3. People

| To | Go to |
| --- | --- |
| Use another device yourself | Settings → Add a device |
| Share one machine | The machine's page → Share |
| Give someone an account without access to your machines | Settings → Invite someone (hub owner only) |

Links work once. Device links last 10 minutes, invitations 3 days.

## Upgrade

- **Direct hub or machine:** `brew upgrade turtty`, or replace the program with the new one, then `turtty service restart`. Sessions keep running, and browsers reconnect by themselves. Before it changes the database format, the hub writes a copy next to `hub.sqlite`.
- **Container:** `docker pull ghcr.io/hwanngo/turtty:latest`, then `docker rm -f turtty` and the `docker run` command from above. The volume keeps the accounts.
- **Cloudflare:** pull the new source, then `just deploy`.

Upgrade the hub before the machines.

### Go back to an earlier version

An earlier hub refuses a database that a later one has changed ("written by a newer version of turtty"). The copy from before the change is `hub.sqlite.v<number>.backup`, next to the database.

- **Direct hub or machine:** download the [release](https://github.com/hwanngo/turtty/releases) and put its `turtty` where the present one is. With Homebrew, first run `brew uninstall turtty`, then put it in a folder on your `PATH`. Then repeat `turtty service install ...` with your options, without any that the earlier version does not know. If the hub refuses the database, [restore](#restore) the copy.
- **Container:** use the image with that version as its tag. If the hub refuses the database, put the copy in its place:

  ```sh
  docker stop turtty
  docker run --rm -v turtty:/data alpine sh -c \
      "cd /data && cp hub.sqlite.v<number>.backup hub.sqlite && rm -f hub.sqlite-wal hub.sqlite-shm"
  docker start turtty
  ```

Version 0.1.0 does not connect a machine that runs a hub to its other hubs.

## Back up

- **Direct:** `(umask 077 && sqlite3 ~/.local/share/turtty/hub.sqlite ".backup backup.sqlite")` is safe while the hub runs. Do not copy the file on its own.
- **Container:** stop it and copy the volume:

  ```sh
  docker stop turtty
  docker run --rm -v turtty:/data:ro -v "$PWD":/backup alpine sh -c "umask 077 && tar -C /data -czf /backup/turtty.tar.gz ."
  docker start turtty
  ```

  On Linux the file belongs to root.
- **Cloudflare:** nothing to do. D1 keeps a history of 7 days on the free plan and 30 days on the paid one.

Keep a backup private. The database holds accounts, public keys and hashed secrets, but also what is needed to send notifications to your browsers: the hub's key for them and an address and secret per browser. It holds no terminal contents. A machine's own keys are in `~/.config/turtty`; without a backup of them, pair the machine again.

### Restore

Everything since the backup is lost, including removals: check afterwards that nobody has access who should not.

- **Direct:** stop the service, replace the database and start again. The two files beside it belong to the old database.

  ```sh
  launchctl bootout gui/$(id -u)/dev.turtty        # Linux: systemctl --user stop turtty
  cd ~/.local/share/turtty
  mv hub.sqlite hub.sqlite.old && rm -f hub.sqlite-wal hub.sqlite-shm
  install -m 600 /path/backup.sqlite hub.sqlite
  turtty service restart
  ```
- **Container:** this empties the volume first.

  ```sh
  docker stop turtty
  docker run --rm -v turtty:/data -v "$PWD":/backup:ro alpine \
      sh -c 'gzip -t /backup/turtty.tar.gz && find /data -mindepth 1 -delete && tar -C /data -xzf /backup/turtty.tar.gz'
  docker start turtty
  ```
- **Cloudflare:** in `crates/hub-worker`, run `pnpm exec wrangler d1 time-travel restore DB --timestamp <time>`, with a time such as `2026-12-24T18:00:00Z`.

## If you lose your passkey

- **Another device is still signed in:** use Settings → Add a device there.
- **Direct:** run `turtty setup-code` on the hub's machine, as the user running it.
- **Cloudflare:** choose a new code of at least 20 letters or digits, store it with `pnpm exec wrangler secret put SETUP_CODE`, and open `https://<your worker>/#/join/<code>`.

Both add a passkey to the owner's account and sign out all of the owner's browsers. Afterwards, remove passkeys you do not recognise in the settings.

## Uninstall

`turtty service uninstall` stops and removes the service. tmux sessions keep running, also those started from the browser. What remains is yours to delete:

| | Where |
| --- | --- |
| The program | `~/.local/bin/turtty`; with Homebrew, `brew uninstall turtty` |
| Settings and machine keys | `~/.config/turtty` |
| The direct hub's accounts and its backups | `~/.local/share/turtty` |
| Logs on macOS, at most about 10 MB each | `~/Library/Logs/turtty.log` and `turtty.old.log` |

When you remove a machine, remove it in the web app too: the machine's page → Remove machine.

A container goes with `docker rm -f turtty`, and its accounts with `docker volume rm turtty`.

On Cloudflare, in `crates/hub-worker`, `pnpm exec wrangler delete` removes the hub, and `pnpm exec wrangler d1 delete turtty` removes its accounts. Neither can be undone.

People's passkeys stay in their password managers, where they can delete them.

## Troubleshooting

| Symptom | Cause |
| --- | --- |
| "Passkey" button fails at once | The page is not at the exact address given as `--public-url` or `PUBLIC_URL` |
| Machine stays offline | Look at the service's log. `the hub does not know it` means it was removed there: `turtty unpair <hub>`, then pair again |
| `another turtty process is already serving` | The service is already running. `turtty agent` serves the others, and that hub as soon as it is free |
| Session list is empty | The service runs as another user, or your tmux uses a custom socket: see [other tmux servers](compatibility.md#other-tmux-servers) |

Set `TURTTY_LOG=debug` for more detail; for the service, repeat `turtty service install ...` with it set.
