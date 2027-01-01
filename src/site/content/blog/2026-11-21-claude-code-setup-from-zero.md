---
title: Build a Rust game with Claude Code: the Space3d setup from zero
description: How to set up Claude Code to build games with the Space3d Rust engine: a paste-in prompt, a plain-text SETUP.md, the CLI install, and the plugin for the Claude Code directory.
date: 2026-11-21
updated: 2027-01-01
slug: claude-code-setup-from-zero
tags: [claude-code, agents, cli, release-notes]
---
A user pasted [the Claude Code page](/claude-code.html) to their Claude and it did not work. The page started at the plugin and never said that the `space3d` command-line tool has to be installed first, and that there are no prebuilt binaries. [Pull request #65](https://github.com/SpaceCorps/Space3d/pull/65) fixed that.

## What changed

- **A paste-in prompt.** The page has one self-contained prompt that tells Claude Code to read [llms-full.txt](/llms-full.txt), fall back to the public repository, install the CLI, run `space3d doctor`, scaffold a game, build it, test it and take a screenshot.
- **The same steps, numbered.** They start at the prerequisites. Installing the plugin is step 4 and optional. A troubleshooting list ends the page.
- **A plain-text twin.** `SETUP.md` is served at [/claude/SETUP.md](/claude/SETUP.md), is the first thing in `llms-full.txt` and is linked first in [llms.txt](/llms.txt).
- **Correct install command.** The getting-started guide and the README now say `cargo install --git https://github.com/SpaceCorps/Space3d space3d-cli`. They previously only showed `--path` from a checkout.

## The plugin

The Claude Code plugin ships the engine's rules as a skill, plus the `AGENTS.md` template. #65 added a plugin README that says what the plugin is, which CLI it needs, and what it runs, sends and fetches, and bumped the plugin to 0.1.1. `claude plugin validate` passes for the plugin and the marketplace, and installing `space3d@space3d` into an isolated config directory worked. [Pull request #69](https://github.com/SpaceCorps/Space3d/pull/69) added an icon, released 0.1.2 and moved the setup text out of the plugin folder.

## How it was checked

The CLI installed with `cargo install --git` on a clean cargo home, with an empty registry and no lockfile, in about three minutes on a Windows machine. `space3d --version`, `space3d doctor` (which reported the missing wasm target with the exact fix) and `space3d new asteroids --template 3d` worked. The page was checked in a browser at desktop width and at 375 px. Linux and macOS installs were not checked then.

## Next

Once the build succeeds, give the agent a visual task. [Capture the same eight views before and after a lighting change](/blog/procedural-jungle-shooter-rust-engine-overgrowth/) and ask which objects changed. For repeat runs, use a [fixed-tick test with a reference image](/docs/testing/).

Read the [CLI reference](/cli/), the [For agents page](/agents/), or the [getting-started guide](/docs/getting-started/). That first install also uncovered a real build bug: see [the glam mint fix and the CI guard](/blog/fresh-resolve-glam-mint-fix-and-ci-guard/).
