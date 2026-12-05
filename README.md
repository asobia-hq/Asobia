<div align="center">

<img src="assets/logo/asobia-icon.svg" width="96" height="96" alt="Asobia">

# Asobia

**Every game in one place. Every game equal.**

An open, local-first game launcher for Windows (Linux later).<br>
Steam, other stores and plain folders on disk become one library, and every game gets the same powers: save snapshots, mods that never break the install, a clean and light launch.

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](#license)
![Status: pre-alpha](https://img.shields.io/badge/status-pre--alpha-orange)
![Platform: Windows](https://img.shields.io/badge/platform-Windows-0078d4)
![Core: Rust](https://img.shields.io/badge/core-Rust-b7410e)
![UI: Qt 6](https://img.shields.io/badge/UI-Qt%206%20Quick-41cd52)

[English](README.md) · [Русский](README.ru.md)

</div>

> [!WARNING]
> **Asobia is pre-release and Windows-first.** There is no installer or release yet, and it is not ready for everyday use.
> What works today is listed under "What works today" below. Everything else in this README is a plan, and it says so.

## What works today

You can build and run these from source (see [CONTRIBUTING.md](CONTRIBUTING.md)):

- **Your Steam library**, read from Steam's local files. No login, and Steam itself is never modified.
- **Your own games:** drop an `.exe` or a shortcut into the window, or use the "Add game" button.
- **Play with a saves copy.** Before a game starts, Asobia copies its saves, and it copies them again after the game closes. If it cannot make a complete copy, it does not start the game unless you say so. Play time is counted too.
- **Getting saves back.** Pick a copy on the Saves page and return to it. Asobia copies the current state first, so a return can always be undone.
- **Where the saves are:** from Steam's cloud data and the community [Ludusavi manifest](https://github.com/mtkennerly/ludusavi-manifest), or a folder you pick.
- **A game page** with a description, pictures and trailers.
- **A live library window** (Qt Quick) with search, sorting, filters, a colour that follows the cover, and English and Russian text.
- **A command line** (`asobia`) for the same save engine, see [docs/cli.md](docs/cli.md).

Not there yet: other stores, plugins, mods, an installer, Linux. Asobia has no official release, so please do not rely on it for saves you cannot lose.

---

## Why another launcher?

Putting games from different stores into one list is no longer special. Store apps are starting to do it themselves. But they are closed clients of their own stores: you can see a game and launch it, and that's it. No save protection, no mods, no way to add a store they don't like.

Asobia goes where store apps won't:

- **Every game is equal.** Whatever Asobia can do, it does for a game from any source, including a random `.exe`.
- **Open to extension.** New stores and sources come as plugins that anyone can write, mirror or fork.
- **Independent.** No account, no server, no ties to a store. Your data stays on your disk.
- **Light.** A small Rust core that all but disappears while you play.

### Where we start: your saves

Asobia stands on five pillars: **one library, saves, mod layers, plugins and stores, a clean and light launch.** We can't build all five at once, so the first release starts with the one no store app does:

> *"I broke my save / the update wiped my progress / the mod corrupted my world. Can I get it back?"*

**Before every launch and after every exit, Asobia quietly takes a snapshot of the game's saves.** If something goes wrong, you roll back in one click. Before restoring, it snapshots the current state too, so a rollback can never make things worse.

Saves are the first step, not the whole idea. The core is designed for all five pillars from day one.

## What Asobia promises

| | Promise | What it means |
|---|---|---|
| 🗂️ | **All your games, one place** | Steam, other stores, mod launchers or a folder with an `.exe`: one library and one click to play. |
| 🤝 | **Every game is equal** | Save backups, playtime, mods and a beautiful game page work the same for any game. Inside Asobia you can't tell which store a game came from. |
| 💾 | **Progress is never lost** | A snapshot before every launch, rollback in one click, and later: move saves between versions and devices. |
| 🧼 | **The game stays clean** | Mods and fixes are applied as removable layers. Asobia can't break your game install. |
| 🪶 | **Stays out of your way** | When a game starts, the window unloads. A tiny tray process is all that's left. The launcher is never more important than the game. |
| 🔌 | **No one's server required** | No account and no Asobia cloud. Your data stays on your disk. It keeps working even if the project disappears. |
| ✨ | **Beautiful on any hardware** | A rich, animated "Cinema" mode on a strong PC and a lightweight "Feather" mode on an old laptop. One app, one switch. |
| 🫶 | **Honest** | No ads, no telemetry and no paywalls. Open source. |

## Features

**First release (v0.1 "Saves", planned; the parts that already work are listed above):**

- 🎮 **Steam library detected automatically.** Asobia reads Steam's local files, needs no login and never modifies the Steam client.
- ➕ **Add any game** by dropping its `.exe` into the window.
- 📸 **Save snapshots before launch and after exit**, plus manual ones. Save locations come from the community [Ludusavi manifest](https://github.com/mtkennerly/ludusavi-manifest) or a folder you pick.
- ⏪ **One-click rollback** with a history, and an automatic "before rollback" safety snapshot.
- 🛡️ **Guard mode.** Your saves are protected even when you start a game from Steam instead of Asobia (opt-in).
- ⏱️ **Playtime tracking** for every game.
- 🎨 **Material 3 Expressive interface.** Springy motion, trailers on hover, and the window takes its colors from the cover of the game you're looking at.
- 🪶 **Feather mode** for weak hardware: no blur, no trailers, short animations. Turns on by itself if your system asks for reduced motion.
- 🌍 English and Russian, full keyboard navigation.

**Later:**

- **More stores:** Xbox / Game Pass, Epic and GOG, then Epic, GOG and Amazon without their own launchers, and Minecraft instances from Prism Launcher.
- **More ways to find saves:** save-location data from the stores themselves and automatic detection of the files a game writes.
- **Plugins** that add stores, metadata sources and tools.
- **Mod profiles as layers** (Thunderstore, BepInEx), assembled at launch and removed without a trace.
- **Clean launch:** see which overlays will attach to a game and turn them off for that game only.
- A glass theme, and automatic switching between Cinema and Feather.
- On demand: a big-screen and gamepad mode, Linux and Steam Deck, save sync through *your* storage, friends without our own server.

## How it works

```mermaid
flowchart LR
    UI["Asobia window<br/>(Qt Quick, unloads during play)"]
    D["asobia daemon<br/>(Rust, tiny, lives in tray)"]
    DB[("Local library<br/>SQLite")]
    S[("Save snapshots<br/>on your disk")]
    P1["Store plugin<br/>(separate process)"]
    P2["Metadata plugin<br/>(separate process)"]
    G["Your game"]

    UI <-->|JSON-RPC| D
    D --- DB
    D --- S
    D <-->|JSON-RPC| P1
    D <-->|JSON-RPC| P2
    D -->|launch, watch, snapshot| G
```

- **The core** is a small Rust daemon. It knows your library, launches games, tracks playtime and takes snapshots.
- **The window** is a thin Qt Quick client. When a game starts, it closes and frees its memory. Open it again from the tray at any time.
- **Plugins** are separate programs that talk to the core over JSON-RPC, not libraries loaded into it. A crashing plugin can't take Asobia down, and plugins can use any open-source license.
- **Even the built-in Steam support** goes through the same interface that plugins use. Adding a new store doesn't require changing the core.
- **Snapshots use an open format:** content-addressed files on your disk. If Asobia is gone, your saves can still be pulled out with ordinary tools.

## Plugins

Plugins are added by link to a plugin repository, much like F-Droid repositories. Asobia comes with an official repository by default, but it's only a default: anyone can mirror it or add their own.

The official repository accepts plugins under **any OSI-approved license**, and every plugin must have public source code. Each plugin shows its license and the permissions it asks for. Closed-source plugins are not accepted.

## What Asobia will never do

- ❌ Patch or modify Steam or any other store client.
- ❌ Bypass DRM or anti-cheat.
- ❌ Ship, list or link sources of pirated games.
- ❌ Collect telemetry or show ads.

Asobia goes online only for things you can see and turn off: covers, the save-location database and update checks.

## Tech stack

| Part | Choice |
|---|---|
| Core | **Rust**, a daemon separate from the window |
| Interface | **Qt 6.12 LTS, Qt Quick / QML**, bridged to Rust with [CXX-Qt](https://github.com/KDAB/cxx-qt) |
| Protocol | JSON-RPC 2.0, the same for the window, the CLI and plugins |
| Storage | SQLite as an index, snapshots as content-addressed files (BLAKE3, zstd) |
| Design | Material 3 Expressive with dynamic color, our own components, spring animations and shape morphing |

Qt is used under the **LGPL-3.0** and is linked dynamically, together with FFmpeg (LGPL) for video. Release builds include their licenses and a way to get their source, and you can swap in your own Qt build.

## Roadmap

| Stage | Focus |
|---|---|
| **Foundation** | Repository, CI, core architecture, plugin interfaces |
| **v0.1 "Saves"** | Steam + manual games, snapshots, rollback, Guard mode, playtime, the new interface |
| **v0.2 "All in one"** | Game Pass, Epic and GOG, covers and descriptions, merging duplicates |
| **v0.3 "Plugins"** | Plugin host, plugin repositories, the first store plugins |
| **v0.4 "Layers"** | Mod profiles assembled at launch, removed after |
| **v0.5 "Clean launch"** | Overlay control, glass theme, automatic Feather mode |
| **v1.0** | Stabilization: the finished client |

After that, or alongside it when people ask: big screen and gamepad, Linux and Steam Deck, save sync, friends.

The order may still change. No dates yet: we'd rather say "when it's ready" than miss promises.

## Built with AI, openly

Asobia is developed with the help of AI coding assistants. We're saying it here, upfront, because it's the honest thing to do. The full policy, for contributors too, is in [CONTRIBUTING.md](CONTRIBUTING.md#using-ai-assistants).

- **Most of the code is written by AI assistants**, directed by the maintainer, who decides what gets built and what ships.
- **Every change passes the same tests and CI.** Code that touches your saves gets extra checks: written invariants, an independent review that only sees the diff and looks for ways to lose data, and mutation tests that check whether the tests catch anything at all.
- **Commits don't carry AI attribution lines**, because an assistant takes part in almost every one of them. The disclosure lives here, at the project level, instead.
- **Contributors may use AI too.** You are responsible for what you submit, and please mention it in the pull request.

## The name

**遊び** (*asobi*) is Japanese for "play", and **-ia** is a Latin suffix for "land". Together, Asobia means **"the land of play"**.

## Contributing

The project is still taking shape, so the most useful contributions right now are ideas, use cases and stories like "I lost my save in game X because...". Open an issue, in any language you like. Code is welcome too: read [CONTRIBUTING.md](CONTRIBUTING.md) first. Security problems go through [SECURITY.md](SECURITY.md), not a public issue.

If you want to read the code, start here:

- `crates/asobia-saves/src/lib.rs`: a map of the save engine;
- `docs/spec/vault-format.md`: how snapshots are stored on disk;
- `docs/spec/save-paths.md`: how a rule like `<winAppData>/Game` turns into the files of a snapshot;
- `docs/spec/saves-invariants.md`: the promises the save engine keeps, and the tests behind each one;
- `client/README.md`: the window and how to build it;
- `cargo xtask check-deps` and `cargo xtask hygiene`: the rules every change must pass.

Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in Asobia is dual-licensed as below, without any additional terms or conditions.

## Credits

Save locations come from the [Ludusavi manifest](https://github.com/mtkennerly/ludusavi-manifest), which is built from [PCGamingWiki](https://www.pcgamingwiki.com/) data. Asobia downloads it on your machine. Thank you to everyone who documents where games keep their saves.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

---

<sub>Asobia is not affiliated with Valve, Epic Games, Microsoft, GOG, Amazon or any other store. All trademarks belong to their owners.</sub>
