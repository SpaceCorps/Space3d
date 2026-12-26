---
title: Deterministic simulation and golden-screenshot tests in a Rust game engine
description: How Space3d tests games without a human: a fixed-tick deterministic simulation driven by step_ticks, simulated input, headless rendering and golden-screenshot comparison under cargo test.
date: 2026-11-22
slug: deterministic-simulation-and-golden-screenshot-tests
tags: [testing, deterministic-simulation, golden-screenshots, rust]
---
Space3d is built so that code, and AI agents writing code, can check a game's behaviour without a person looking at it. Three rules from the project's [AGENTS.md](https://github.com/SpaceCorps/Space3d/blob/main/AGENTS.md) make that possible.

## 1. The simulation is deterministic

Game logic runs in `Stage::FixedUpdate` at a fixed tick rate, 60 Hz by default. In tests, time is driven by the application: `App::step_ticks(n)` advances exactly n ticks, never wall-clock time. The [shield_demo example](/blog/shield-demo-3d-shields-rust/) uses it to check that the same inputs produce the same result across runs and across graphics quality tiers.

## 2. Input is simulated

The test harness, `space3d-test`, creates a headless application and can feed it keyboard, mouse and touch input. A test can press a key, step a number of ticks and assert on the world.

## 3. Pictures are compared with golden images

Rendering can run with no window and, when a test needs pixels, with offscreen capture. A golden-screenshot test compares a render with a stored reference image. The CLI helps: `space3d test` runs the suite, summarises failures and, the first time, creates golden screenshots under `tests/__screenshots__/` for you to review and commit. See the [CLI reference](/cli/).

GPU tests skip, rather than fail, when no graphics adapter is available, so the same suite runs on machines without one. Windowed runs from tests, scripts or agents also never take the developer's focus.

## Why it matters

A flaky test hides real bugs, and we found several that way: see [fixing flaky tests at the root](/blog/fixing-flaky-tests-at-the-root/). A deterministic simulation turns "it sometimes fails" into "this input fails", which an agent can replay.

## Try it

```sh
space3d new asteroids --template 3d
cd asteroids
space3d test
space3d run --headless --frames 120
```

Read the [testing guide](/docs/testing/) and the [Claude Code setup](/blog/claude-code-setup-from-zero/).
