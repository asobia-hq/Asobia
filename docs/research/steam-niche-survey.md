# Steam niche survey (2026-11-12)

Research by a subagent for the idea of an open-source multi-store launcher. V = verified from a fetched page or the GitHub API, I = inferred. Out of scope: DRM bypass, emulators and unlockers.

## 1. Account switchers
- V: TcNo Account Switcher, GPL-3.0 (https://github.com/TCNOco/TcNo-Acc-Switcher, wiki: Platform: Steam). Reads accounts from `loginusers.vdf`; a switch sets registry `AutoLoginUser` + `RememberPassword=1`, closes and restarts Steam. Needs "remember password" at first login; signing out inside Steam invalidates tokens. CLI: `TcNo-Acc-Switcher.exe +s:<steamid64>`, `tcno://s:<id>`, `--list-accounts=Steam --json`. Repo pushed 2026-11-09, last release 2025-11-20.
- V: same trick in sw2719/steam-account-switcher (MIT), coldfix/steam-acolyte (Unlicense), danielchalmers/SteamAccountSwitcher (MIT, stale).
- I: a switch takes roughly 10-30 s (shutdown + cold start + auto-login).

## 2. Several Steam clients at once
- V: one Steam per OS environment; a sandbox is a fresh environment. Sandboxie-Plus GPL-3.0, v1.18.8 (2026-10-17). Command line: `Start.exe /box:BoxName "C:\Program Files (x86)\Steam\steam.exe"` (+ `/wait`, `/hide_window`, `/elevate`).
- V: supporter certificate gates Application Compartment, privacy/security-enhanced boxes, RAM disk (encryption, proxy, DNS filter need Advanced pack). Multi-instance Steam not listed as gated. Weak report: a sandboxed game window closed after ~5 min until a certificate was applied.
- I: sharing one `steamapps` between boxes risks races on `appmanifest_*.acf`; use a separate library per box.
- Anti-cheat (user reports): VAC session error after 10-20 min in a second sandboxed account (CS); EasyAntiCheat "OpenEvent failed"; BattlEye kicks for blocked programs. Pattern: refuse to start or kick; ban risk unproven. Vanguard: no data.

## 3. Steam Families
- V (SteamDB guide 2026-07-02): up to 6 members, **members must be in the creator's country** (store region checked at invite), excludes F2P / third-party-launcher / opted-out / region-conflicting titles, one player per copy at a time, one-year cooldowns, VAC ban on a shared game bans both accounts. PC Gamer: UK writer could not share with a relative in Spain.
- Verdict: cannot cover a RU + EU account pair.

## 4. Headless libraries
| Tool | License | Last release | Notes |
|---|---|---|---|
| SteamKit2 (C#) | LGPL-2.1 | 3.5.0, 2026-10-19 | active |
| DepotDownloader | GPL-2.0 | 3.4.0, 2025-05-09 (pushed 2026-11) | downloads owned depots |
| node-steam-user | MIT | 5.2.3, 2025-05-25 | login (password/refresh token ~200 days, Steam Guard), friends, presence, chat, owned apps/packages/depots, PICS |
| steamctl (Python) | MIT | 0.9.5, 2022-10 | stale |
| steam-tui | MIT | 0.3.0, 2024-05 | wraps steamcmd (I) |
- None can launch DRM games. Same logonID twice from one IP kicks the first session.
- V: SSA bans automation tools; Valve doesn't review third-party software (ASF thread). I: read-only use is low but nonzero risk; avoid idling/farming.

## 5. Lighter official client
- Valve wiki lists `-no-browser`, `-cef-disable-gpu`, `-nofriendsui`, `-silent`; community says `-no-browser`/`-vgui` were removed from current clients.
- SteamTinkerLaunch pauses steamwebhelper around games (Linux only).
- NoSteamWebHelper (GPL-3.0) = DLL mod in the Steam folder (file modification). Forks: xowny/NoSteamWebHelper-Reloaded, southtowne/NoSteamWebHelper (2026).
- I: a launcher could suspend `steamwebhelper.exe` itself during play; no packaged Windows tool found.
- Millennium (MIT, v3.6.2 2026-10-18): theming/plugin framework, hooks the client, no lighter-UI claim.

## 6. How launchers integrate Steam
- Hydra (MIT): parses `appmanifest_*.acf`, launches via `steam://` URL, syncs playtime on exit, Web API via an access token from an OpenID-style login, imports Steam Family shared apps.
- Heroic (GPL-3.0): only adds non-Steam shortcuts (`shortcuts.vdf`).
- Playnite: Web API key or public profile + local install detection.
- Common core: `libraryfolders.vdf` + `appmanifest`, `steam://rungameid/<id>`, `steam://install/<id>`.

## Best legitimate architecture
- Real Steam client stays the DRM host; never touch its files.
- Account switch by local state (`loginusers.vdf`, `AutoLoginUser`, `RememberPassword`, restart), TcNo-style.
- Library without Steam running from `libraryfolders.vdf`/`appmanifest`; owned list + playtime from the Web API with the user's token; launch via `steam://rungameid`.
- Optional zero-restart parallel accounts via Sandboxie-Plus boxes with separate libraries, with anti-cheat warnings.
- Optional read-only presence/owned-games module on node-steam-user or SteamKit2.
- Lighten Steam by suspending steamwebhelper during play and launch flags, not patching.
- Families won't work for RU + EU.
