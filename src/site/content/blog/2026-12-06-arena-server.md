---
title: Dedicated Game Server in Rust: Authoritative Arena with Prediction
description: A dedicated, authoritative Rust game server with Space3d: player service, rooms, client prediction, interpolation and bots, run locally with multiplayer_arena.
date: 2026-12-06
updated: 2026-12-14
slug: dedicated-game-server-rust-authoritative-arena
tags: [daily, networking, server, examples]
image: /img/blog/2026-12-06-arena-server.webp
image_width: 1280
image_height: 314
alt: Terminal output of the Space3d multiplayer_arena server starting: a warning about the public dev key ring, the HTTP server listening on ports 7777 and 9090, the game server registering and an arena room being created
---

A dedicated server is the part of multiplayer that decides who is right. In Space3d it is a library, not a framework you have to bolt on: `space3d-server` runs the authoritative game, `space3d-replication` is the shared protocol and prediction code that also compiles for the browser, and `src/examples/multiplayer_arena` is the smallest complete game on top. Every player drives a cube around a square arena with WASD, the server owns the state, and clients only send input. The picture above is the real log of that server starting in its built-in dev configuration.

This post follows one run: what the two server roles are, what the shared protocol looks like, how prediction and interpolation are split, how to run the server with bots, what you can ask the running server, and what the docs say about scale. Facts come from the [server guide](/docs/server/), the [game server design](/docs/design/game-server/) and the example's source.

## What runs where in a Space3d game server?

Two roles in one library. The player service (PS) owns accounts, sessions, profiles, leaderboards, matchmaking, lobbies and the fleet registry, and clients talk to it over HTTPS JSON (`/v1/*`). The game server (GS) owns rooms, where a room is an isolated simulation of 1 to N players ticking at a fixed rate on a shard thread, and clients reach it over WebSocket at `/play`. The `role` config key picks what a process runs:

| `role` | runs | typical use |
|---|---|---|
| `all-in-one` | PS and GS, joined by an in-process fleet link | development, small games, a single VM |
| `player-service` | PS only, the stock `space3d-server` binary | scale-out |
| `game-server` | GS only, registered over the fleet WebSocket | scale-out, one per node or pod |

The join path is: guest login to the PS, quick play, a signed join ticket with the room spec, then `Hello` over the WebSocket to the GS, which verifies the ticket offline. The ticket lives 60 seconds and is single-use, per the design doc. The transport underneath is the one from the [chat post](/blog/websocket-chat-rust-game-networking-non-blocking/), so the [networking guide](/docs/networking/) applies here too.

## What does the shared protocol look like?

One plugin, added by the server's rooms and by every client, which registers what is replicated, what the player sends and what is predicted. From [`src/examples/multiplayer_arena/src/lib.rs`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/multiplayer_arena/src/lib.rs):

```rust
impl Plugin for CubesProtocol {
    fn build(&self, app: &mut App) {
        // `ReplicationPlugin` registers `Transform` (predicted for the owner, interpolated for
        // everyone else) and `Name`.
        app.add_plugin(ReplicationPlugin::default())
            .replicate::<CubeColor>("cubes.color")
            .add_input::<CubeInput>("cubes.input")
            .add_sim_system("cubes::drive", drive);
    }
}
```

The registration list is hashed into a schema hash, so a client built from a different version is refused with `Reject(SchemaMismatch)`. Input is state, not edges: `CubeInput` carries two `i8` axes in `-127..=127`, so repeated and redundant inputs are harmless, and a `sanitize` method clamps `i8::MIN` so the axes stay symmetric.

## How are prediction and the server kept in sync?

By running the same function. `drive` is the only predicted gameplay: it runs once per tick on the server, and once per predicted (and replayed) tick on the client that controls the cube.

```rust
pub fn drive(ctx: &mut SystemCtx) {
    let dt = ctx.resources.expect::<SimTime>().dt_secs();
    for (t, input) in ctx
        .world
        .query_mut::<(&mut Transform, &PlayerInput<CubeInput>)>()
        .with::<&Simulated>()
    {
        let step = input.0.direction() * SPEED * dt;
        t.translation.x = (t.translation.x + step.x).clamp(-HALF_EXTENT, HALF_EXTENT);
        t.translation.z = (t.translation.z + step.z).clamp(-HALF_EXTENT, HALF_EXTENT);
    }
}
```

It is deterministic: it reads only `SimTime` and the `PlayerInput<CubeInput>` of `Simulated` entities, which on the server is every cube and on a client only the controlled one. Everyone else's cube is interpolated: per the design doc remote entities render at the server estimate minus an adaptive delay, with extrapolation capped at 100 ms. The arena is a square of 24 metres (`HALF_EXTENT` 12) and the speed is 5 m/s at full stick. For the background, see [client-side prediction](https://en.wikipedia.org/wiki/Client-side_prediction) and the general term [netcode](https://en.wikipedia.org/wiki/Netcode). The same fixed-step idea is why the [physics post](/blog/physics-engine-rust-rapier-playground/) simulates in `FixedUpdate`.

## How do I run it locally with bots?

```text
cargo run -p multiplayer_arena --bin server
cargo run -p multiplayer_arena --bin client -- --ps http://127.0.0.1:7777 --name alice
cargo run -p multiplayer_arena --bin client -- --headless --bot --ps http://127.0.0.1:7777 --name bot-1 --seconds 10
```

With no arguments the server runs the built-in dev config from `src/examples/multiplayer_arena/server.toml`: all-in-one, loopback binds, one shared port for `/v1` and `/play`, `tick_hz = 60.0`, `send_interval = 2` (snapshots at 30 Hz), dev auth on and the public dev signing key, which logs a warning and which `env = "production"` refuses. The first line of the picture is that warning. The bot is `Wander`, which picks a new random direction every one to two seconds and is deterministic per seed, so tests replay exactly. The client prints a one-line summary on exit.

![A headless bot's log: guest login, join ticket received, connecting, connected and synced, followed by the one-line summary with frames, cubes, RTT and bandwidth](/img/blog/2026-12-06-arena-server-2.webp)

The picture above is the headless bot's real output, and the last line is the client summary (`state=Connected`, cube count, `rtt_ms`, bytes per second, `rollbacks`, `resim_ticks`). The windowed client is the same program without `--headless`; its window title shows connection state, RTT, cube count, rollbacks and bandwidth.

## What can I ask the running server?

The admin port (9090, loopback only in dev) serves `/healthz`, `/readyz`, `/metrics` (Prometheus format) and `/admin/v1/rooms`. With three bots connected, the room listing in my run looked like the picture below: one room in the `arena` mode, `running`, three of 16 players, and a `tick_p99_us` of 164 microseconds on my machine. That number is a single local sample, not a benchmark; the guide's own recorded figures are further down.

![The admin API of the running arena server: one running room with three players of sixteen, the connected players gauge and the readyz answer](/img/blog/2026-12-06-arena-server-3.webp)

Quick play fills open arena rooms of 16 before opening a new one, as the `[[matchmaking.queues]]` entry in the config says. On shutdown (Ctrl-C or SIGTERM) clients get a `ShuttingDown` notice, rooms write a final checkpoint, clients are disconnected with `ServerShutdown` and the process exits 0.

## How far does it scale?

The guide records a load test: 200 bots on one Apple M4 Max running server and bots together, 10 rooms of 20 moving cubes, with a mean tick of 0.084 ms, p99 of at most 0.5 ms, no skipped ticks, about 55 MB RSS, and each client receiving about 7.8 KB/s and sending about 0.8 KB/s of application data. It says plainly to size real games by measuring them, because tick cost grows with game logic, entities per room and clients per room. A room is single-threaded and the design target is under 5 ms p99 for 200 clients. Horizontally you run N `game-server` processes behind one player service, each with a stable `server_id`, and the guide has Docker and Kubernetes sections. A lossy-network acceptance test (100 ms RTT, 5 percent loss each way) reports the own pawn 100 percent exact after reconciliation. The v1 limits are listed too: a single player-service instance and WebSocket as the only transport, so loss shows as head-of-line stalls.

## Watch it

The GDC talk [Overwatch Gameplay Architecture and Netcode](https://www.youtube.com/watch?v=W3aieHjyNvw) is a good companion to prediction and reconciliation, and the [Space3d engine reel](https://spacecorps.tech/blog/media/space3d-engine.mp4) shows the engine. A [dedicated server](https://en.wikipedia.org/wiki/Dedicated_server) is defined on Wikipedia, and the [SpaceCorps blog](https://play.spacecorps.tech/blog/) follows the game built on this stack, with a post on its [clan dungeons](https://play.spacecorps.tech/blog/2026-12-14-clan-dungeons/).

## Questions developers ask

### Do clients send state or input?

Input only. Clients send intent, and the server is authoritative; the client predicts its own cube and the server's answer wins on a mismatch, with a replay of the predicted ticks.

### What stops an old client joining a new server?

The schema hash. The registration list is hashed, and a client built from a different version is refused with `Reject(SchemaMismatch)`. During a rolling deploy that changes the schema, old and new clients land on their own servers.

### Does it run in the browser?

The client crate compiles for `wasm32`, and the example client runs on the web, taking its options from the page URL (`?ps=...&name=alice`). The server is native only.

## Try it

Space3d is open source. Read [`multiplayer_arena`](https://github.com/SpaceCorps/Space3d/blob/main/src/examples/multiplayer_arena/src/lib.rs), the [server guide](/docs/server/) and the [game server design](/docs/design/game-server/), and open an issue on [GitHub](https://github.com/SpaceCorps/Space3d) if your room's tick runs over budget.
