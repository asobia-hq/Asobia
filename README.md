<div align="center">

<img src="assets/logo/asobia-icon.svg" width="96" height="96" alt="Asobia">

# Asobia

**Every game in one place. Every game equal.**

**Tōji 0.0.1** · Windows x64 · Prerelease

[English](README.md) · [Русский](README.ru.md) · [Build from source](CONTRIBUTING.md#building-and-testing) · [License](#license)

</div>

Asobia brings your Steam games, Epic games and games you add yourself into one library. It can keep local copies of your saves before and after a play session. If a game overwrites a save you care about, open **Saves**, choose an earlier copy and put it back.

> [!IMPORTANT]
> Tōji is an early preview. Keep a separate backup of saves you care about. Check which files Asobia found before relying on a copy. Some games keep progress online or in locations Asobia cannot detect.

## Try Tōji

Look for the `toji` prerelease under **Releases**. When Windows builds are attached, choose one of the following.

| File | How to start |
| --- | --- |
| `Asobia-0.0.1-win64-Setup.exe` | Run Setup for your Windows account and open Asobia from the Start menu. |
| `asobia-0.0.1-win64.zip` | Extract the whole archive into an empty folder and run `asobia-ui.exe` there. Keep the DLLs and subfolders beside it. |

Both packages require Windows x64 and the system-wide Microsoft Visual C++ v14 Redistributable (x64), version `14.44.35211.0` or later. Setup checks the installed version and shows the Microsoft download link if you need to install or update it separately. Then choose **Retry** or run Setup again. For the ZIP, install the runtime before opening `asobia-ui.exe`. The separate Microsoft installer may ask for administrator approval with either package. [Download the x64 runtime from Microsoft](https://aka.ms/vc14/vc_redist.x64.exe)

The Windows build produces unsigned packages, each with a matching `.sha256` file for checking the download. The **Source code** archives contain the project files. To build those, follow the [build instructions](CONTRIBUTING.md#building-and-testing) and the [Qt setup](client/README.md#building).

Setup installs into `%LOCALAPPDATA%\Programs\Asobia`. Both versions keep your library, settings and save copies in `%LOCALAPPDATA%\Asobia` by default. The save copies live in its `vault` folder. Uninstalling the application leaves this data in place.

## Your first game

1. **Open the library.** Asobia reads locally available Steam and Epic Games Launcher data. For a game in a folder, drop its `.exe` or shortcut into the window, or choose **Add game**.
2. **Choose what to show.** In **Settings → Library**, turn individual Steam or Epic profiles on or off. A shared game stays visible while any known owner is enabled. The red door signs you out of Epic after confirmation. The switch only changes visibility.
3. **Select Play.** Asobia looks for saves using sources such as Steam Cloud rules and the [Ludusavi manifest](https://github.com/mtkennerly/ludusavi-manifest). If it asks to play without a copy, that session may leave you without a recovery point.
4. **Open Saves** once the game has closed. Asobia saves your current files before putting an earlier copy back, so you can undo the change. Check any warnings about an incomplete copy or skipped files. Close Steam before restoring files in its cloud folders.

## What works in this preview

- Search, sort and filter games. The window picks up colours from the artwork, and games without a cover get a generated design.
- Open a game page for playtime, screenshots and trailers where available. Previews stop when the window is minimised or a game is running.
- Connect Epic accounts in Settings. Asobia asks before downloading [legendary](https://github.com/legendary-gl/legendary), a separate program used for Epic downloads. The queue supports pause, resume and cancel.
- Use the [command line](docs/cli.md) to work with save copies. The [storage format](docs/spec/vault-format.md) and [restore procedure](docs/spec/restore.md) are documented.
- Choose English, Russian, Simplified Chinese, Spanish, Brazilian Portuguese, German, French, Japanese or Korean. Translations are drafts and native-speaker reviews are welcome.

**Limits.** Some games still require their store client. Tōji cannot yet launch games installed only through legendary. If Asobia cannot tell which profile owns an Epic game, it hides the game only when at least one Epic profile is listed and all of them are off. Guard mode for launches outside Asobia, mod layers and Linux support are planned.

## Local data and network access

You do not need an Asobia account. The library and save copies stay on your computer. Asobia can contact external services for store pages, artwork, trailers, the save-location manifest, sign-in and downloads. **Settings → Trailers and network** has separate controls for media and game downloads. There are no ads, telemetry or paid feature gates.

Save-location rules come in part from the [Ludusavi manifest](https://github.com/mtkennerly/ludusavi-manifest), based on contributions to [PCGamingWiki](https://www.pcgamingwiki.com/). Thanks to everyone who documents where games keep their saves.

## How it works

The Qt Quick window talks to a Rust daemon over [local JSON-RPC](docs/spec/ipc.md). The daemon scans the library, follows game sessions and manages saves. SQLite indexes the library. Save copies use content-addressed files on disk. The Steam and Epic providers can run in separate processes.

- [Client and Qt Quick components](client/README.md) · [Launch and playtime](docs/spec/launch.md)
- [Provider interface](docs/spec/providers.md) · [Epic integration](docs/spec/legendary.md)
- [Save engine](crates/asobia-saves/src/lib.rs) · [Safety checks for saves](docs/spec/saves-invariants.md)
- [Windows packaging and third-party notices](docs/packaging.md)

## Roadmap

Tōji **0.0.1** comes before **0.1**. The plans below may change.

| Stage | Focus |
| --- | --- |
| 0.1 · Saves | Save protection, including opt-in monitoring of games launched outside Asobia |
| 0.2 · All in one | More stores, broader Epic support and merging duplicate games |
| 0.3 · Plugins | Plugin repositories and more providers |
| 0.4 · Layers | Reversible mod profiles that leave game files intact |
| 0.5 · Clean launch | Per-game overlay controls and a lightweight interface |
| 1.0 | Stability and everyday use |

Asobia does not bypass DRM or anti-cheat, modify store executables or provide sources of pirated games.

## Built with AI, openly

AI coding assistants write much of the code. The maintainer directs the work, reviews changes and decides what ships. Changes to save handling require extra care, including tests against the [save invariants](docs/spec/saves-invariants.md). Contributors can use assistants and should describe their role in the pull request. See the [AI policy](CONTRIBUTING.md#using-ai-assistants).

## Contributing

Issues in any language are welcome. Tell us which game and store you used, what you tried and what happened. Remove names, local paths and sign-in information from logs and screenshots. Report vulnerabilities privately as described in [SECURITY.md](SECURITY.md). See [CONTRIBUTING.md](CONTRIBUTING.md) for builds, tests, translations and contribution terms.

## License

Asobia is available under the [MIT License](LICENSE-MIT) or [Apache License 2.0](LICENSE-APACHE), at your option. Bundled third-party components keep their own licences.

<sub>Asobia is independent of Valve, Epic Games, Microsoft, GOG, Amazon and other stores. All trademarks belong to their owners.</sub>
