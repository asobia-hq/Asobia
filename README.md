<div align="center">

# 遊 Asobia

**Every game in one place. Your progress, never lost.**

An open, local-first game launcher for Windows (Linux later).<br>
Steam, other stores and plain folders on disk become one library. Every game gets save snapshots and one-click rollback.

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](#license)
![Status: pre-alpha](https://img.shields.io/badge/status-pre--alpha-orange)
![Platform: Windows](https://img.shields.io/badge/platform-Windows-0078d4)
![Core: Rust](https://img.shields.io/badge/core-Rust-b7410e)
![UI: Qt 6](https://img.shields.io/badge/UI-Qt%206%20Quick-41cd52)

[English](README.md) · [Русский](README.ru.md)

</div>

> [!WARNING]
> **Asobia is in the design stage.** There is no release yet, and nothing here is ready to install.
> This README describes what we are building, not what already works.

---

## Why another launcher?

Many apps can already pull games from different stores into one list. Very few of them can answer a simpler question:

> *"I broke my save / the update wiped my progress / the mod corrupted my world. Can I get it back?"*

Asobia is built around that question. **Before every launch it quietly takes a snapshot of the game's saves.** If something goes wrong, you roll back in one click. Before restoring, it also snapshots the current state, so a rollback can never make things worse.

This works the same way for every game, whatever store it came from.

## What Asobia promises

| | Promise | What it means |
|---|---|---|
| 🗂️ | **All your games, one place** | Steam, other stores, mod launchers or a folder with an `.exe`: one library and one click to play. |
| 🤝 | **Every game is equal** | Save backups, playtime, mods and a beautiful game page work the same for any game. Inside Asobia you can't tell which store a game came from. |
| 💾 | **Progress is never lost** | A snapshot before every launch, rollback in one click, and later: move saves between versions and devices. |
| 🧼 | **The game stays clean** | Mods and fixes are applied as removable layers. Asobia can't break your game install. |
| 🪶 | **Stays out of your way** | When a game starts, the interface unloads. A tiny tray process is all that's left. The launcher is never more important than the game. |
| 🔌 | **No one's server required** | No account and no Asobia cloud. Your data stays on your disk. It keeps working even if the project disappears. |
| ✨ | **Beautiful on any hardware** | A rich, animated mode on a strong PC and a lightweight "Feather" mode on an old laptop. One app, chosen automatically. |
| 🫶 | **Honest** | No ads, no telemetry and no paywalls. Open source. |

## Features

**First release (v0.1, planned):**

- 🎮 **Steam library detected automatically.** Asobia reads Steam's local files, needs no login and never modifies the Steam client.
- ➕ **Add any game by pointing at its `.exe`.**
- 📸 **Save snapshots before launch and after exit**, using the community [Ludusavi manifest](https://github.com/mtkennerly/ludusavi-manifest) of save locations.
- ⏪ **One-click rollback**, with an automatic "before rollback" safety snapshot.
- ⏱️ **Playtime tracking** for every game.
- 🎨 **Material 3 Expressive interface.** Springy motion, and the whole window takes its colors from the cover of the game you're looking at.
- 🪶 **Feather mode** for weak hardware: no blur and no heavy effects.

**Later:**

- More stores: Epic, GOG, Amazon, Xbox / Game Pass, and Minecraft instances from Prism Launcher.
- Plugins that add new stores, metadata sources and tools.
- Mod profiles applied as layers (Thunderstore, BepInEx, Modrinth) and removed without a trace.
- Save sync through *your* storage: a folder, Syncthing, WebDAV, rclone.
- Friends and invites without our own server (Discord Rich Presence, Nostr).
- **Clean launch:** see which overlays will attach to a game and turn them off for that game only.
- A big-screen and gamepad mode for TVs and handhelds, a glass theme, and Linux support.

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

    UI <-->|JSON| D
    D --- DB
    D --- S
    D <-->|JSON| P1
    D <-->|JSON| P2
    D -->|launch, watch, snapshot| G
```

- **The core** is a small Rust daemon. It knows your library, launches games, tracks playtime and takes snapshots.
- **The window** is a thin Qt Quick client. When a game starts, it closes and frees its memory. Open it again from the tray at any time.
- **Plugins** are separate programs that talk to the core over JSON, not libraries loaded into it. A crashing plugin can't take Asobia down, and plugins can use any open-source license.
- Even the built-in Steam support goes through the same interface that plugins use. Adding a new store doesn't require changing the core.

## Plugins

Plugins are added by link to a plugin repository, much like F-Droid repositories. Asobia comes with an official repository by default, but it's only a default: anyone can mirror it or add their own.

The official repository accepts plugins under **any OSI-approved license**, and every plugin must have public source code. Each plugin shows its license. Closed-source plugins are not accepted.

## What Asobia will never do

- ❌ Patch or modify Steam or any other store client.
- ❌ Bypass DRM or anti-cheat.
- ❌ Ship, list or link sources of pirated games.
- ❌ Collect telemetry or show ads.

## Tech stack

| Part | Choice |
|---|---|
| Core | **Rust** |
| Interface | **Qt 6 Quick / QML**, bridged to Rust with [CXX-Qt](https://github.com/KDAB/cxx-qt) |
| Storage | SQLite + plain files on disk |
| Design | Material 3 Expressive with dynamic color, plus our own spring animations and shape morphing |

Qt is used under the **LGPL-3.0** and is linked dynamically. Release builds include Qt's license and a way to get its source, and you can swap in your own Qt build.

## Roadmap

| Stage | Focus |
|---|---|
| **Foundation** | Repository, CI, core architecture, plugin interfaces |
| **v0.1 "Saves"** | Steam + manual games, snapshots, rollback, playtime, the new interface |
| **v0.2 "All in one"** | More stores, covers and descriptions, the rich and Feather modes |
| **Linux** | Native Linux build, handheld-friendly controls |
| **"Layers"** | Mod profiles assembled at launch, removed after |
| **"No borders"** | Third-party plugins, save sync, friends, co-op |

The order may still change. No dates yet: we'd rather say "when it's ready" than miss promises.

## Built with AI, openly

Asobia is developed with the help of AI coding assistants. We're saying it here, upfront, because it's the honest thing to do.

What that means in practice:

- A human decides what gets built, reviews the changes and is responsible for what ships.
- Every change goes through the same tests and CI as any other code.
- AI-written code is held to the same bar as human code. If it isn't understood, it doesn't get merged.

## The name

**遊び** (*asobi*) is Japanese for "play", and **-ia** is a Latin suffix for "land". Together, Asobia means **"the land of play"**.

## Contributing

The project is still taking shape, so the most useful contributions right now are ideas, use cases and stories like "I lost my save in game X because...". Open an issue.

Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in Asobia is dual-licensed as below, without any additional terms or conditions.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

---

<sub>Asobia is not affiliated with Valve, Epic Games, Microsoft, GOG, Amazon or any other store. All trademarks belong to their owners.</sub>
