# Architecture

```
browser ──wss──▶ hub ◀──wss── turtty service ──pty──▶ tmux / herdr
```

| Crate | Contents |
| --- | --- |
| `protocol` | Messages, binary frames, version negotiation |
| `hub-core` | Accounts, passkeys, machines, sharing and relay rules, without any I/O |
| `hub-native` | The direct hub: axum, SQLite, embedded web app |
| `hub-worker` | The Cloudflare hub: Worker, D1, one Durable Object per machine. A workspace of its own, built for wasm |
| `turtty` | The service and command line; `serve` includes the direct hub |
| `conformance` | One black-box test suite that both hubs must pass |

`web/` holds the React app.

## Terminal streams

Every open terminal is one browser WebSocket and one client process, such as `tmux attach`, in a pseudo-terminal on the machine. All browsers share the machine's single connection; the hub assigns each a channel number and fills it in itself.

Each output byte has an offset. The service keeps what the browser has not acknowledged, and keeps the client for 2 minutes after the browser has gone. A browser that reconnects sends the epoch and the next offset it needs:

- The client is still there: output continues at that byte.
- It is not, because 2 minutes have passed or the service has restarted: a new client is attached and tmux redraws the screen.

The browser acknowledges what it has drawn. At most 64 KiB is on its way to one browser, and 256 KiB over the whole connection; beyond that, each terminal may still have 16 KiB on its way. The service stops reading from the pseudo-terminal when it holds 512 KiB, so a slow browser slows down its own client instead of filling memory, and no output is thrown away. Other clients are unaffected. This also bounds what the hub has to hold.

A browser says when nobody can see a terminal. It then gets one frame every 5 seconds instead of up to 30 or more a second, which spares batteries and, on Cloudflare, requests. The client stays attached, so nothing has to be redrawn, a session with `destroy-unattached` survives, and a bell still arrives, if later.

Input has no acknowledgements. If more than 1 MiB waits for a program that is not reading, the terminal is disconnected. Dropping only what does not fit would join unrelated pieces of text.

While old output is replayed, the terminal emulator may answer old queries. Those answers are dropped, or they would arrive as typed text.

## Files and scrollback

These use the connection that lists a machine's sessions, not that of a terminal, so a large file does not hold up typing. A machine says in its session list whether it takes files and how large; the web app offers nothing that a machine from before 0.2 would not understand.

A file is announced with its name and size, then sent in frames that carry their offset. The browser sends at most 256 KiB beyond what the machine has confirmed as stored. If the connection ends before the file is complete, what arrived is deleted, and nothing is resumed.

Scrollback is read once from tmux and handed out from its end in pages of 64 KiB. The machine keeps what it has not handed out yet, so that the pages fit together although the program goes on writing.

## Notifications

`turtty notify` leaves its words in an option of the tmux session. It needs no way to talk to the service, and works for whoever can use that tmux server.

The service looks for these and for bells: every 5 seconds it asks tmux which windows have rung, and it scans the output of terminals that nobody can see. It reports a bell to the hub with the people who have the session on screen. The hub picks everyone else who may see the machine and wants to know, encrypts a message for each of their browsers (RFC 8291), and sends it to the browser's push service with its own key (RFC 8292). Nothing is queued or retried: the push service keeps a message for up to 4 hours, and a newer one for the same session replaces it. The browser wakes `web/public/sw.js`, which shows the notification. That worker does nothing else and caches nothing.

## Reconnecting

Both sides ping every 25 seconds and reconnect with random, growing delays up to 30 seconds. The hub ends connections that have been silent for 70 seconds. A browser retries at once when it comes back online or to the foreground. The hub holds no terminal state, so restarting it loses nothing.

## The Durable Object

It may be evicted from memory at any time while its sockets stay open, so everything it knows about a socket is attached to that socket. Pings are answered by the runtime without waking it. An alarm runs only while a browser is watching, to notice machines that vanished without closing and access that has ended. Counters that matter only while a request is waiting, or while a machine still has input to read, stay in memory.

## Database

Both hubs use the same SQL and the same `migrations/`. D1 has no interactive transactions, so conditions live inside the statements, and callers learn only whether a statement changed something.

## Not included, on purpose

There is no queue, outbox, cache server or circuit breaker. A hub is a single writer with little data, terminal input must never be retried on its own, and bounded buffers with acknowledgements already handle overload.
