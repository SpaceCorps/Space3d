---
title: WebSocket Chat in Rust: Non-Blocking Game Networking
description: A WebSocket chat server and clients in one Rust binary with Space3d's net crate: HTTP and WebSocket on every platform, and a frame that never waits on the network.
date: 2026-12-06
slug: websocket-chat-rust-game-networking-non-blocking
tags: [daily, networking, websocket, examples]
image: /img/blog/2026-12-06-networking-chat.webp
image_width: 1280
image_height: 826
alt: Terminal output of the Space3d multiplayer_chat demo: a server listening on localhost, two clients connecting, and both bots, alice and bob, seeing the same six chat lines and join notices
---

The simplest honest test of a game engine's networking is a chat room: if a slow socket can stall your frame, you will notice here first. The `multiplayer_chat` example in Space3d is a WebSocket server and its clients in one small binary, built with no window, no renderer and no audio, and every network call in it is driven by engine systems that only poll. The picture above is the demo's real terminal output: a server on localhost, two scripted bots, alice and bob, and the six chat lines that both of them received.

This post walks through the `space3d-net` crate as the example uses it: what the crate provides on each platform, how a server and a client are written, how reconnects are handled, and how the demo checks itself. All claims come from the [networking guide](/docs/networking/) and the example's source.

## What does space3d-net provide?

HTTP and WebSocket clients on every platform, and HTTP and WebSocket servers on native. The guide's table:

| piece | native | web |
|---|---|---|
| `Http` client | reqwest + rustls | `fetch` |
| `WsClient` / `WsConnection` | tokio-tungstenite + rustls | browser `WebSocket` |
| `HttpServer`, `WsServer` | axum + tower-http | not available |
| `Channel<T>`, `Codec`, `Frame` | yes | yes |

All I/O runs on the background runtime from `space3d-tasks`, so engine systems only poll tasks and channels and a slow network never stalls a frame. `NetPlugin` (part of `DefaultPlugins`) inserts `Http` and `WsClient`, runs HTTP callbacks and emits `Events<WsEvent>` in `PreUpdate`, and when a `WsServer` resource exists it emits `Events<ServerEvent>`. The underlying libraries are [tokio](https://tokio.rs) and [axum](https://github.com/tokio-rs/axum) natively, and the browser's [WebSocket API](https://developer.mozilla.org/en-US/docs/Web/API/WebSockets_API) on the web; the protocol itself is described on [Wikipedia](https://en.wikipedia.org/wiki/WebSocket). The same non-blocking idea for asset downloads is in the [async loading post](/blog/async-asset-loading-rust-game-engine/).

## How do you write the server?

You create a `WsServer`, listen, keep the handle alive, and handle `ServerEvent`s in a system. From [`multiplayer_chat`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/multiplayer_chat/src/main.rs):

```rust
let server = WsServer::new();
let handle = server
    .listen(([127, 0, 0, 1], port))
    .unwrap_or_else(|e| panic!("cannot listen on port {port}: {e}"));
let url = handle.ws_url("/");
// NetPlugin turns a `WsServer` resource's inbox into `Events<ServerEvent>` every PreUpdate.
app.insert_resource(server);
```

Dropping the handle shuts the server down, so the example stores it in a `ChatServer` resource next to a map of nicknames. The event handler is a plain `match`:

```rust
ServerEvent::Message { client, message } => {
    let Some(text) = message.as_text() else { return };
    if let Some(nick) = text.strip_prefix("/nick ") {
        let nick = nick.trim().to_owned();
        server.broadcast(format!("* {nick} joined"));
        chat.names.insert(client, nick);
    } else {
        let name = chat.names.get(&client).cloned()
            .unwrap_or_else(|| format!("#{}", client.0));
        server.broadcast(format!("[{name}] {text}"));
    }
}
ServerEvent::Disconnected { client, reason } => {
    let name = chat.names.remove(&client).unwrap_or_else(|| format!("#{}", client.0));
    server.broadcast_except(client, format!("* {name} left"));
}
```

The protocol is the example's own: a client first sends `/nick NAME`, then chat lines, and the server broadcasts `[NAME] text` plus `* NAME joined` and `* NAME left` notices. `WsServer` also has `send`, `broadcast`, `broadcast_except`, `disconnect` and `clients`, and `ServerEvent::{Connected, Message, Disconnected}` arrive in order per client. For a server that also serves files and a JSON API, the guide shows `HttpServer::new().bind(..).serve_spa("dist/web").get_json(..).ws("/ws", &ws).start()` on one port; `space3d serve` is built on the same `HttpServer`.

## How do clients connect and survive a dropped socket?

`WsClient::open` returns a connection id, `send` queues messages until the socket opens, and events come back as `Events<WsEvent>` with `Opened`, `Message` and `Closed` kinds. The interactive client in the example opens with a reconnect policy:

```rust
let connection = app.resources.expect_mut::<WsClient>()
    .open_with(url, WsConfig::default().reconnect(ReconnectPolicy::default()));
```

`WsEventKind::Closed { reason, reconnecting }` tells you whether the client is trying again, and the guide has one rule worth remembering: after a reconnect you get another `Opened`, so send your handshake there, not only at start-up. A real chat client would resend `/nick`. Blocking reads from stdin live on their own thread in the example, and the engine only polls the channel, which is the same pattern for anything blocking: keep it off the frame.

![The dedicated server and a stdin client: the server prints a connection, the client prints connected, joined and its own chat lines](/img/blog/2026-12-06-networking-chat-2.webp)

The picture above is a second run, with the server and the client started as separate processes. The client's lines came from piped input rather than a keyboard, and the server printed that alice left when the pipe closed (`closed by client`).

## What is HTTP like in the same crate?

Callback or task style. The callback runs on the main thread with full `SystemCtx` access:

```rust
ctx.resources.expect::<Http>().get_json_then("https://example.com/motd.json", |ctx, r: Result<Motd, NetError>| {
    if let Ok(motd) = r { ctx.resources.insert(motd.text); }
});
```

The task style is `let mut task = http.get(..)` and `task.poll()` from a system. Requests support headers, JSON bodies, timeouts and retry policies, and `Http::fetch` exposes the raw future for composing inside other async code, such as an asset source that loads over HTTP.

## How does the demo check itself?

Run with no arguments, it starts a server on port 0 (a free port) plus two bots in-process, and a referee system exits once every bot has seen every chat line, or gives up after 15 seconds:

```rust
let done = bots.0.iter()
    .all(|b| b.received.iter().filter(|l| l.starts_with('[')).count() >= total_lines);
if done || elapsed > Duration::from_secs(15) { /* print what each bot saw, then */ ctx.send(AppExit); }
```

In my run it printed `demo finished: 6 chat lines delivered to every client`. There is also a unit test (`demo_delivers_every_line`) that does the same with a stepped `App`; the deterministic testing approach is the subject of [fixing flaky tests at the root](/blog/fixing-flaky-tests-at-the-root/) and the [testing guide](/docs/testing/).

## Run it

```text
cargo run -p multiplayer_chat                                   # demo: server + 2 bots in-process, exits when done
cargo run -p multiplayer_chat -- --server --port 9001          # dedicated server
cargo run -p multiplayer_chat -- --client ws://127.0.0.1:9001 --name alice   # type lines on stdin
```

The crate depends on `space3d` with `default-features = false, features = ["net"]`, so no window or renderer is compiled in. The example runs on the minimal plugin set: `MinimalPlugins::new().tick_rate(60.0)` plus `NetPlugin::default()`. When you outgrow chat, the next step is the [dedicated game server post](/blog/dedicated-game-server-rust-authoritative-arena/), which builds an authoritative, predicted game on top of the same transport.

## Watch it

For the theory of what you are skipping by using a simple relay, Glenn Fiedler's [What every programmer needs to know about game networking](https://gafferongames.com/post/what_every_programmer_needs_to_know_about_game_networking/) is the classic read, and the GDC talk [Overwatch Gameplay Architecture and Netcode](https://www.youtube.com/watch?v=W3aieHjyNvw) shows a production design. The [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine itself, and the [SpaceCorps blog](https://play.spacecorps.tech/blog/) follows the game.

## Questions developers ask

### Will a slow server freeze my game window?

No. All I/O runs on the background runtime and systems only poll tasks and channels, so a slow network never stalls a frame.

### Does this work in the browser?

The clients do: `Http` uses `fetch` and `WsClient` uses the browser WebSocket. The servers (`HttpServer`, `WsServer`) are native only. See [every example now runs in your browser](/blog/examples-run-in-your-browser/).

### Where do I go for typed, sequenced messages?

`space3d_net::channel`, where `Channel<T>` with a `Codec` gives typed, sequenced, tick-stamped messages over any transport, including a snapshot and input replication example in its docs.

## Try it

Space3d is open source. Read [`multiplayer_chat/src/main.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/multiplayer_chat/src/main.rs), the [networking guide](/docs/networking/) and the [server guide](/docs/server/), and open an issue on [GitHub](https://github.com/SpaceCorps/Space3d) if a reconnect behaves differently from the guide.
