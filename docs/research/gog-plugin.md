# GOG plugin (research, 2026-12-05)

How an Asobia plugin could list, install, update, launch and back up GOG
games, with and without GOG Galaxy. Research only; no code.

Legend: **VERIFIED** = I read the source or the primary page myself.
**REPORTED** = secondary source, not checked on a real machine.
**GUESS** = my inference.

## 1. Verdict

- **GOG is the easiest store to launch from**: its games are DRM-free
  by policy, install as ordinary folders and carry a plain JSON file with
  the program to start. Installed games can be found and launched with
  **no GOG tool at all**, read-only.
- The hard part is the **owned-but-not-installed list, installing and
  cloud saves**, which need GOG's private API. The only open engine is
  `gogdl` (Heroic's fork, GPL-3.0), and it is deliberately **not** a
  full CLI: it has no "list my games" command. The library list is done
  by Heroic's TypeScript, which we cannot copy (GPL).
- Recommended layering:
  1. **Local layer, no account:** installed games from the registry and
     `goggame-<id>.info` files (section 3), launched directly.
  2. **Optional Galaxy layer:** if Galaxy is installed, read its
     database read-only for extra info (section 4). Fragile; Galaxy is
     being rebuilt for 2027.
  3. **Account layer:** log in once; library list through our own small
     HTTP client (to be written; needs a decision), install, update and
     cloud saves through `gogdl` (section 5 to 7).

## 2. The tools, and when they last moved

| Tool | License | Last release | Notes |
|---|---|---|---|
| gogdl (`Heroic-Games-Launcher/heroic-gogdl`) | GPL-3.0 | v1.4.1 on 2026-11-30 (v1.4.0 on 2026-10-28, v1.3.1 on 2026-10-16) | Python. Windows x64 and arm64 `.exe` assets (about 12 MB). Created 2022-01-18. README: "This is **not** user friendly cli, it's meant to be used by some other application" (VERIFIED). |
| Heroic Games Launcher | GPL-3.0 | 2.22.4 on 2026-10-15; 3.0.0 beta 2 on 2026-12-05 | Does the library list, install bookkeeping, cloud-save paths in TypeScript. 2.22.4 fixed GOG login (a custom user agent tripped a Cloudflare check); beta 2 moved to gogdl 1.4.1 (VERIFIED, release notes). |
| GOG Galaxy | proprietary | 2.1.13.83 listed as released in 2026-11 (UpdateStar, REPORTED) | A new Galaxy for Windows and macOS is announced for 2027, with an official Linux version; GOG says cloud saves, auto-updates and rollbacks stay (REPORTED: [GamingOnLinux](https://www.gamingonlinux.com/2026/11/a-new-gog-galaxy-is-coming-in-2027-with-full-linux-support/), announced at GOG's showcase on 2026-11-05). |
| comet (`imLinguin/comet`) | Apache-2.0 | v0.4.1 on 2026-10-28 | Open implementation of Galaxy's communication service for the SDK bundled with games: achievements and online features for games started without Galaxy (VERIFIED: repo description; behavior not tested). |

Sources: GitHub API for the repos (2026-12-05),
[gogdl README](https://github.com/Heroic-Games-Launcher/heroic-gogdl),
[Heroic releases](https://github.com/Heroic-Games-Launcher/HeroicGamesLauncher/releases).

Upstream `gogdl` (imLinguin) was not found at the old address (404);
Heroic's repository is the live one.

## 3. Local layer: installed games without any tool (read-only)

- **Registry** (REPORTED, several independent sources):
  `HKLM\SOFTWARE\WOW6432Node\GOG.com\Games\<gameID>` (and the 64-bit view
  `HKLM\SOFTWARE\GOG.com\Games`). A dump of a real game shows `path`,
  `gameID`, `gameName`, `exe`, `exeFile`, `launchCommand`, `launchParam`,
  `workingDir`, `productID`, `rootgameid`, `ver`, `buildId`,
  `uninstallCommand` ([Vortex wiki](https://github.com/Nexus-Mods/Vortex/wiki/MODDINGWIKI-Developers-General-Game-detection),
  [GameFinder](https://www.nuget.org/packages/GameFinder/1.2.0), a
  [registry dump](https://www.regfiles.net/registry/baldurs-gate-3-registry)).
- **Uninstall entries** (VERIFIED, Playnite's GOG plugin
  [Gog.cs/GogLibrary.cs](https://github.com/JosefNemec/PlayniteExtensions/tree/master/source/Libraries/GogLibrary),
  MIT): keys named `<id>_is1` with Publisher `GOG.com` (Inno Setup); the
  plugin skips `GOGPACK` entries.
- **The game's own folder** (VERIFIED, gogdl `launch.py`/`imports.py` and
  Heroic's `library.ts`): `goggame-<id>.info` (JSON) in the install
  folder (on macOS under `Contents/Resources`). It has `name`,
  `rootGameId`, `buildId`, `language(s)` and `playTasks`. A play task
  (VERIFIED, Playnite's `GogGameTaskInfo.cs`) has `isPrimary`, `type`
  (`FileTask` or `URLTask`), `path`, `workingDir`, `arguments`, `link`,
  `name`. Files `goggame-<id>.id` can carry `buildId`. DLC have their own
  `goggame-<dlcid>.info` in the same folder (Heroic matches
  `goggame-(\d+)\.info`).
- **Launch without Galaxy:** run the primary `FileTask`'s `path` (relative
  to the install folder) with `arguments` and `workingDir`. That maps
  directly to `LaunchStep::Spawn { exe, args, cwd }` and
  `TrackingHint::ProcessTree`. No token, no network. Playnite does
  exactly this, with an optional "start through Galaxy" setting
  (VERIFIED).
- Mapping to the contract: `external_id` = game id; `title` = `name` or
  registry `gameName`; `install` = `installed` when the exe file exists,
  `incomplete` when the folder exists but not the exe, `unavailable` when
  the drive is not there; `<base>` = the install folder;
  `<storeGameId>` = the game id (the ludusavi manifest has GOG ids, see
  the saves doc).
- Games installed by hand from GOG's offline installers also write the
  registry keys (REPORTED), so this layer works for them too.
- **Linux and macOS:** `start.sh` (Linux native) or the `.app` bundle; Heroic
  and gogdl handle both (VERIFIED in `launch.py`). Out of scope for v0.1.

## 4. Galaxy's local database (optional, read-only)

- `C:\ProgramData\GOG.com\Galaxy\storage\galaxy-2.0.db` (SQLite), REPORTED
  by the [Galaxy export script wiki](https://github.com/AB1908/GOG-Galaxy-Export-Script/wiki/Query)
  and a GOG forum thread. Tables named by independent projects:
  `GameLinks` (`releaseKey`), `GamePieces`, `GamePieceTypes`,
  `InstalledBaseProducts`, `ProductConfiguration`, `PlayTasks` (GoG2Steam
  filters `isPrimary = 1`), `Users`, `LimitedDetails`. **I did not
  read its schema; names come from search results.**
- It holds more than the GOG store: games from Steam, Epic and others the
  user connected inside Galaxy 2.0 (GUESS from the release-key design;
  test). Using it would blur "which store owns this game", so I would
  take only GOG-owned release keys, and only for owned-not-installed
  titles and play time, if at all.
- Risks: Galaxy may keep the file open; open it read-only and copy-free
  (`mode=ro`, as our store crate does for the author's data) and expect
  it to change when the 2027 client arrives. **Do not depend on it.**
  The local layer above and the account layer cover the same ground
  without it.
- Galaxy's own cloud-save state is on GOG's servers and in Galaxy's
  folders; I found no documented local format and would not read it.

## 5. Authentication (account layer)

- **Flow** (VERIFIED, gogdl `auth.py`, Heroic `WebView/index.tsx`): the
  user opens
  `https://auth.gog.com/auth?client_id=46899977096215655&redirect_uri=https%3A%2F%2Fembed.gog.com%2Fon_login_success%3Forigin%3Dclient&response_type=code&layout=galaxy`,
  logs in on GOG's page, and the redirect URL carries `code=...`.
  `gogdl auth --code <code>` swaps it for tokens (`auth.gog.com/token`).
  Heroic captures the redirect in an embedded window; Asobia can do the
  same trick as for Epic: show the URL, let the user paste the final
  address or the code. No password passes through Asobia.
- **Client id and secret** are GOG Galaxy's public ones, hard-coded in
  gogdl (`46899977096215655` and a secret; VERIFIED). Same
  "impersonating the official client" shape as Epic, see section 9.
- **Token storage:** the file passed as `--auth-config-path`; Heroic
  uses `$XDG_CONFIG_HOME/heroic/gog_store/auth.json` (VERIFIED README).
  `AuthorizationManager` writes it as **plain JSON** with the access and
  refresh tokens, `user_id` and expiry; it refreshes when expired
  (VERIFIED). For Asobia: a path inside our own data folder, never in
  logs or snapshots.
- **Hosts** (VERIFIED, `constants.py` and Heroic `library.ts`):
  `auth.gog.com`, `embed.gog.com`, `api.gog.com`,
  `content-system.gog.com`, `gog-cdn-fastly.gog.com` (downloads, signed
  secure links), `cloudstorage.gog.com` (saves), `galaxy-library.gog.com`
  (library), `remote-config.gog.com` (per-game cloud-save settings),
  `gamesdb.gog.com` and `gameplay.gog.com` (metadata, sessions),
  `users.gog.com`, `images.gog-statics.com`.

## 6. Library list, install, update, launch (account layer)

- **Owned games:** gogdl cannot list them (VERIFIED: its sub-commands
  are `auth`, `download`/`repair`/`update`, `info`, `redist`, `import`,
  `launch`, `save-sync`, `save-clear`, `lang-match`). Heroic gets the
  list from `GET` on the host `galaxy-library.gog.com`, path `users`, then `<user_id>`, then `releases`
  with `Authorization: Bearer <access_token>`, paged with
  `next_page_token` (VERIFIED, `library.ts`), then enriches with
  `api.gog.com/products/<id>`, `api.gog.com/v2/games/<id>` and
  `gamesdb.gog.com`. Playnite's older plugin used
  `https://www.gog.com/account/getFilteredProducts` (VERIFIED, MIT).
  None of these endpoints is documented by GOG. Community write-ups:
  [GameLauncherResearch wiki](https://github.com/Lariaa/GameLauncherResearch/wiki/)
  and [lgogdownloader](https://github.com/Sude-/lgogdownloader)
  (linked from gogdl's README; **their licenses were not checked**).
  Options for the plugin: (a) write a ~100-line HTTP client in the plugin
  from the endpoint list (the API shape is facts, not code; fine if we
  do not copy Heroic's source), or (b) skip the account list in v1 and
  only show installed games. Decision for the author.
- **Install/update/repair:** `gogdl download <id> --path <dir> [--lang xx]
  [--branch ...] [--platform windows]`; `gogdl info <id>` prints the
  download size (VERIFIED, `args.py`). Gen 1 and gen 2 content manifests
  are handled (`--force-gen`). `gogdl redist` fetches redistributables
  (`content-system.gog.com/dependencies/repository`). Progress is text
  with a progress bar (GUESS: needs log parsing like legendary).
- **Updates:** compare the installed `buildId` in `goggame-<id>.info`
  with `content-system.gog.com/products/<id>/os/windows/builds?generation=2`
  (VERIFIED in Heroic `library.ts`).
- **Launch:** locally from `goggame-<id>.info` (section 3), or
  `gogdl launch <path> <id> --platform windows` which runs the primary
  play task and optionally wine, prefix and wrapper (VERIFIED). There is
  no secret in a GOG launch line, unlike Epic. Games with the Galaxy SDK
  (achievements, multiplayer) may expect Galaxy's communication service;
  `comet` exists for that (REPORTED/VERIFIED description) and Heroic uses
  it from version 2.x (GUESS). Plain single-player games do not care.
- **Offline:** installed games run offline. GOG's "offline installers"
  need no account at all (REPORTED: GOG FAQ-level knowledge, not
  re-verified today).

## 7. Cloud saves

- `gogdl save-sync <local path> <game id> [--name ...] [--timestamp ...]`
  and `save-clear` (VERIFIED, `args.py`, `saves.py`). It lists the cloud
  folder at `cloudstorage.gog.com`, classifies each file by md5 and
  mtime against a stored timestamp, and decides `UPLOAD`, `DOWNLOAD`,
  `NONE` or `CONFLICT` (VERIFIED, `saves.py` `SyncAction.classify`). The
  caller supplies the timestamp and the preferred action.
- The **local save path and the cloud directory name come from GOG's
  remote config**: `GET https://remote-config.gog.com/components/galaxy_client/clients/<clientId>?component_version=...`,
  where `clientId` is in the game's `goggame-<id>.info` (VERIFIED in
  Heroic `library.ts`, `parseGOGCloudStorage`). The plugin would need to
  reproduce this lookup (a GET, public data; GUESS: no token needed for
  that call, unverified). Not every game supports Galaxy cloud saves;
  GOG's defaults mention 200 MB per game (REPORTED, third-party guide).
- Fit with Asobia: same ordering rule as Epic (our snapshot first, then
  cloud download, game, then upload), per-game switch, default off.

## 8. Linux

gogdl handles Linux-native games (`start.sh`) and wine for Windows ones;
Heroic's 3.0 beta 2 notes mention a Linux-install fix in gogdl 1.4.1
(VERIFIED). A Galaxy for Linux is promised for 2027 (REPORTED). Same
`BrokeredTool` question as Epic.

## 9. Legal and terms-of-service risk

- **Low**, the lowest of the stores here: GOG sells DRM-free games and its
  own FAQ-level policy is that games work without Galaxy (REPORTED).
  Launching the game files we downloaded or installed raises no
  anti-circumvention issue.
- Using GOG's private API with Galaxy's client id is the same grey zone as
  Epic (impersonating the client). Heroic's FAQ says it is "unlikely" to
  be banned for using Heroic with Epic or GOG, and notes that GOG users
  log in on GOG's website while Heroic keeps only a token (VERIFIED,
  [FAQ](https://heroicgameslauncher.com/faq)). I found no report of a GOG
  ban. GOG's terms of use were **not read** (open question).
- Cloudflare in front of GOG's login already broke a client once (Heroic
  2.22.4): requests must look like normal clients and backoff politely.
- Do not use Galaxy's installer or cache to get at other users' data;
  we never touch Galaxy's login (`GalaxyClient` token files). Never
  patch Galaxy (principle 4).

## 10. Licenses and what Asobia may ship

- Run gogdl (**GPL-3.0**) as a separate `.exe`. Keep its code outside the plugin.
  Ship it unmodified with the GPL text, version and source
  link, or better download a pinned release with a hash after the user's
  "yes".
- The plugin code stays `MIT OR Apache-2.0`. The local layer (registry,
  `goggame-*.info`) needs no GPL tool at all, so **GOG installed-games
  support can be fully permissive-licensed and bundled**. That is a point
  in favour of starting with it.
- Playnite's GOG plugin is MIT: usable as a reference and, with its
  copyright notice kept, as source of small pieces of code.
- comet is Apache-2.0: compatible with our core even if we ever wanted to
  bundle it (not planned).

## 11. What the plugin would need from the host

See `store-plugins-summary.md`. For GOG: registry read (already exists:
`read_registry`) with enumeration of subkeys (new), `read_file` and
`list_dir` on install folders (exist), HTTPS to the hosts in section 5,
run `gogdl`, a secret slot.

## 12. Not checked

- Nothing was run; no GOG login; no real `goggame-*.info` or registry
  key read on a machine. Field names come from Playnite, gogdl and
  Heroic sources and a registry dump.
- Galaxy DB schema, GOG terms, whether the remote-config call needs a
  token, comet's current role in Heroic, licenses of the community API
  write-ups.
