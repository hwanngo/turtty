# Architecture

```
browser ──wss──▶ hub ◀──wss── tmux-browser service ──pty──▶ tmux / herdr
```

| Crate | Contents |
| --- | --- |
| `protocol` | Messages, binary frames, version negotiation |
| `hub-core` | Accounts, passkeys, machines, sharing and relay rules, without any I/O |
| `hub-native` | The direct hub: axum, SQLite, embedded web app |
| `hub-worker` | The Cloudflare hub: Worker, D1, one Durable Object per machine. A workspace of its own, built for wasm |
| `tmux-browser` | The service and command line; `serve` includes the direct hub |
| `conformance` | One black-box test suite that both hubs must pass |

`web/` holds the React app.

## Terminal streams

Every open terminal is one browser WebSocket and one client process, such as `tmux attach`, in a pseudo-terminal on the machine. All browsers share the machine's single connection; the hub assigns each a channel number and fills it in itself.

Each output byte has an offset. The service keeps the last 1 MiB per terminal. A browser that reconnects sends the epoch and the next offset it needs:

- Still available: output continues at that byte.
- Too old, or the service has restarted: a new client is attached and tmux redraws the screen.

The browser acknowledges what it has drawn. The service stops reading from the pseudo-terminal when 256 KiB is unacknowledged, so a slow browser slows down its own client instead of filling memory. Other clients are unaffected. This also bounds what the hub has to hold.

While old output is replayed, the terminal emulator may answer old queries. Those answers are dropped, or they would arrive as typed text.

## Reconnecting

Both sides ping every 25 seconds and reconnect with random, growing delays up to 30 seconds. A browser retries at once when it comes back online or to the foreground. The hub holds no terminal state, so restarting it loses nothing.

## The Durable Object

It may be evicted from memory at any time while its sockets stay open, so everything it knows about a socket is attached to that socket. Pings are answered by the runtime without waking it. An alarm runs only while a browser is watching, to notice machines that vanished without closing.

## Database

Both hubs use the same SQL and the same `migrations/`. D1 has no interactive transactions, so conditions live inside the statements, and callers learn only whether a statement changed something.

## Not included, on purpose

There is no queue, outbox, cache server or circuit breaker. A hub is a single writer with little data, terminal input must never be retried on its own, and bounded buffers with acknowledgements already handle overload.
