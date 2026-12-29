<div align="center">

<img src="web/public/icon.svg" width="112" height="112" alt="">

# turtty

Your tmux sessions, from any browser.

</div>

A small service on each Linux or macOS machine connects out to a hub you run yourself. Open the hub's web app on a laptop or a phone, sign in with a passkey, and carry on in the same sessions you left at your desk.

- **No open ports.** Machines only make outbound connections, so they work behind NAT and firewalls.
- **Survives bad networks.** Output is numbered byte by byte. After a short interruption the terminal continues exactly where it stopped.
- **Your sessions stay tmux sessions.** Attach from a local terminal at the same time. Closing the browser, or stopping the service, leaves them running.
- **Notifications.** A phone or laptop tells you when a session rings the bell, or what `turtty notify "Build is ready"` says.
- **Made for coding agents too.** Paste a screenshot or drop a file, and its path on the machine is typed at the prompt. Search what has scrolled away, and keep the commands you use most one press away.
- **Sharing.** Invite someone to one machine, to watch or to take control. Withdraw it and they are disconnected at once.
- **Any device.** Phones, tablets and desktops, by touch or keyboard, in English, Spanish, Brazilian Portuguese, Vietnamese, Simplified Chinese and Japanese.
- **Self-hosted.** Run the hub in your own Cloudflare account, or as a single binary on a private network such as Tailscale or ZeroTier.

## Choose a hub

| | Cloudflare | Direct |
| --- | --- | --- |
| Reachable from | Anywhere | Your private network, or anywhere [through a tunnel](docs/setup.md#direct-with-cloudflare-tunnel) |
| Runs on | A Worker, D1 and Durable Objects in your account | One binary with SQLite |
| You need | A Cloudflare account | An HTTPS name, for example from Tailscale |

Both offer the same features and pass the same test suite. Your machines connect outward to the hub, so they need no public address and no open port.

## Start

With [Homebrew](https://brew.sh), on macOS or Linux:

```sh
brew install hwanngo/tap/turtty
```

There are also [archives](https://github.com/hwanngo/turtty/releases) for both, and a [container image](docs/setup.md#direct-in-a-container) of the hub.

To try it on one machine:

```sh
turtty serve --public-url http://localhost:7681
```

Open the link it prints to create your account. For a real installation, follow the [setup guide](docs/setup.md).

## Documentation

- [Setup](docs/setup.md): both hubs, machines, services, upgrades, backups and recovery
- [Configuration and compatibility](docs/compatibility.md): presets, tmux, herdr, DSH, browsers
- [Security](docs/security.md): what is protected, and what you trust
- [Architecture](docs/architecture.md): how the parts fit together
- [Passkeys in the Worker](docs/passkeys.md): why one crate is patched

## Develop

You need Rust, Node.js 24 or later, pnpm, [just](https://just.systems) and tmux 3.2 or later.

```sh
just build      # target/release/turtty
just dev        # hub, service and web app with live reload
just check      # everything a change has to pass
```

`just` lists all recipes.

## License

MIT. turtty contains other people's work, whose licenses are in [licenses.txt](web/public/licenses.txt); every hub serves it, and Settings links to it. `scripts/build-notices` writes that file again after a dependency changes.

`crates/hub-worker/vendor/webauthn-rs-core` is under MPL-2.0. Terminals are set in CaskaydiaCove Nerd Font Mono from [Nerd Fonts](https://www.nerdfonts.com) 3.5.1, which combines Cascadia Code with [several icon sets](web/src/fonts/LICENSE); `scripts/build-fonts` recreates the files. The interface is set in [Hanken Grotesk](https://github.com/marcologous/hanken-grotesk), under the SIL Open Font License.
