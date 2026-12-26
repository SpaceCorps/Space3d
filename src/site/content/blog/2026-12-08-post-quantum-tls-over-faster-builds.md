---
title: Post-quantum TLS: why we turned down a faster build
description: Space3d keeps aws-lc-rs, so native HTTPS can use the X25519MLKEM768 post-quantum key exchange, even though switching to ring would have shortened cold builds.
date: 2026-12-08
slug: post-quantum-tls-over-faster-builds
tags: [security, networking, rust, release-notes]
---
Space3d native games make HTTPS requests with post-quantum TLS key exchange available out of the box. This week we nearly traded that for a faster build, and decided not to. This post says what the trade was, what we checked, and where the protection stops.

## What was on the table?

While [making engine builds faster](https://github.com/SpaceCorps/Space3d/blob/main/src/docs/build-speed.md), one dependency stood out. The engine's TLS library, [rustls](https://github.com/rustls/rustls), uses [aws-lc-rs](https://github.com/aws/aws-lc-rs) for its cryptography, and `aws-lc-sys` compiles a C library from source. In our cold-build timings on Windows that build script ran for 430 to 900 seconds, and the networking crates waited for it.

[Pull request #105](https://github.com/SpaceCorps/Space3d/pull/105) swapped it for [ring](https://github.com/briansmith/ring). It built, and its CI passed.

## How much time would it have saved?

Less than the build script's own duration suggests. With 6 Cargo jobs on a busy machine the build is limited by total work, so we estimated roughly 1 to 2.5 minutes of wall time on a cold build. A machine with idle cores could save more. Rebuilds after editing your own code would not change.

## What would it have cost?

Post-quantum key exchange. With aws-lc-rs, rustls offers [X25519MLKEM768](https://datatracker.ietf.org/doc/draft-ietf-tls-ecdhe-mlkem/), a hybrid of classical X25519 and [ML-KEM](https://csrc.nist.gov/pubs/fips/203/final). The ring backend does not offer it.

The reason to care today is "harvest now, decrypt later": someone who records encrypted traffic now could try to decrypt it years from now with a large enough quantum computer. A hybrid key exchange is meant to hold as long as either of its two halves does.

Connections over ring would still have been encrypted with TLS 1.2 or 1.3. They would only have lost that extra protection. A minute or two on a cold build is not worth removing it from every game built on the engine, so we closed the pull request.

## Does it actually negotiate it?

We checked with the engine's own client builder rather than trusting the dependency list:

```rust
let client = space3d_net::http_client_builder().build()?;
let trace = client.get("https://pq.cloudflareresearch.com/cdn-cgi/trace").send().await?.text().await?;
```

The response from Cloudflare's test server reported `tls=TLSv1.3` and `kex=X25519MLKEM768`. This was one HTTPS request from a Windows desktop build. We did not run the same probe for the WebSocket client or on other platforms; the WebSocket client is set to use the same aws-lc-rs provider.

## Where does this protection stop?

- **The server has to support it.** Key exchange is negotiated. Against a server or load balancer without X25519MLKEM768, the connection uses a classical group.
- **`http://` and `ws://` are not encrypted.** Use `https://` and `wss://` for anything real.
- **Game servers terminate TLS in front.** As the [server guide](/docs/server/) says, TLS ends at your ingress or load balancer, so what players negotiate is decided there.
- **Web builds use the browser.** In WebAssembly the engine uses the browser's `fetch` and `WebSocket`, so the browser chooses the cryptography.
- **A game can override it.** If your game installs its own rustls crypto provider first, that one is used where the engine relies on the process default.
- **Certificates are separate.** This is about key exchange. It does not make certificate signatures post-quantum.

## What we did instead for build speed

The build got faster without touching security. [One integration-test binary per crate](https://github.com/SpaceCorps/Space3d/pull/100) and [rust-lld on Windows](https://github.com/SpaceCorps/Space3d/pull/104) took a cold `cargo test --workspace --no-run` from 30.6 to 21.2 minutes on our machine, with other builds running, so expect about 20 % noise.

See the [networking guide](/docs/networking/) for the HTTP and WebSocket clients.
