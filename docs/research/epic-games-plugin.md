# Epic Games plugin (research, 2026-12-05)

How an Asobia plugin could list, install, update and launch Epic Games
Store games, with and without the Epic Games Launcher (EGL). Research
only; no code.

Legend: **VERIFIED** = I read the source or the primary page myself.
**REPORTED** = a secondary source (search result, forum, issue), not
checked on a real machine. **GUESS** = my inference, to be tested.

## 1. Verdict

- **Feasible, and the best-supported of the four stores** apart from
  Steam. Everything runs through one external program, `legendary`
  (GPL-3.0), driven as a separate process with `--json` output.
- Two layers, in this order:
  1. **Read-only layer, no account needed:** if EGL is installed, read its
     manifest folder to list installed games (section 3).
  2. **Legendary layer, needs the user to log in once:** owned games that
     are not installed, install, update, repair, launch without EGL,
     cloud saves (sections 4 to 8).
- Main risks: Epic's API is private and legendary impersonates the
  launcher's own OAuth client (section 9); the launch command carries a
  short-lived secret (section 6); upstream legendary was almost dormant
  from Dec 2023 to Aug 2026 and just revived (section 2).

## 2. The tools, and when they last moved

| Tool | License | Last release | Last commit | Notes |
|---|---|---|---|---|
| legendary (upstream, now `legendary-gl/legendary`; `derrod/legendary` redirects there) | GPL-3.0 | 0.21.1 on 2026-09-08; 0.21.0 on 2026-08-04; before that 0.20.34 on 2023-12-08 | 2026-11-04 | Python. Prebuilt Windows x64 and arm64 `.exe` (about 17 MB each) in the release assets. 0.21.0 notes say "after years of slumber upstream is back" and backport Heroic's fork changes. |
| Heroic's legendary fork (`Heroic-Games-Launcher/legendary`) | GPL-3.0 | 0.20.43 on 2026-04-22 | 2026-11-24 | What Heroic ships. Lags the upstream version number but gets the same fixes. |
| Heroic Games Launcher (app) | GPL-3.0 | 2.22.4 on 2026-10-15 (stable); 3.0.0 beta 2 on 2026-12-05 (pre-release) | 2026-12-05 | Electron/TypeScript. Uses legendary for Epic. Its 2.22.2 notes say it moved to legendary 0.21.1. |
| Epic Games Launcher | proprietary | n/a | n/a | Only read, never patched (AGENTS principle 4). |

Sources (all VERIFIED through the GitHub API on 2026-12-05):
https://github.com/legendary-gl/legendary/releases ,
https://github.com/Heroic-Games-Launcher/legendary/releases ,
https://github.com/Heroic-Games-Launcher/HeroicGamesLauncher/releases .

Takeaway: legendary is the only practical engine, it is alive again, and
two forks exist. Pick upstream 0.21.x as the reference and test against
Heroic's fork too (a user may already have one of them).

## 3. Reading the Epic launcher's own data (read-only)

Works only when EGL is installed. No login, no network, no process.

| What | Where | Source |
|---|---|---|
| Installed-game manifests | `%PROGRAMDATA%\Epic\EpicGamesLauncher\Data\Manifests\*.item` (JSON) | VERIFIED: legendary `legendary/lfs/egl.py`; Playnite's Epic plugin reads the same folder ([EpicLauncher.cs](https://github.com/JosefNemec/PlayniteExtensions/blob/master/source/Libraries/EpicLibrary/EpicLauncher.cs), MIT) |
| Install list | `%PROGRAMDATA%\Epic\UnrealEngineLauncher\LauncherInstalled.dat` (JSON, `InstallationList`) | REPORTED: Vortex wiki and r2modman issue, found by search ([Vortex wiki](https://github.com/Nexus-Mods/Vortex/wiki/MODDINGWIKI-Developers-General-Game-detection), [r2modman #1973](https://github.com/ebkr/r2modmanPlus/issues/1973)) |
| Launcher program | uninstall registry entry "Epic Games Launcher", else `C:\Program Files (x86)\Epic Games\` or `C:\Program Files\Epic Games\` | VERIFIED: Playnite `EpicLauncher.InstallationPath` |

A `.item` file has (VERIFIED, legendary `models/egl.py`): `AppName`,
`DisplayName`, `AppVersionString`, `InstallLocation`, `LaunchExecutable`,
`LaunchCommand`, `CatalogItemId`, `CatalogNamespace`, `MainGameAppName`,
`InstallSize`, `InstallationGuid`, `bCanRunOffline`,
`bIsIncompleteInstall`, `bNeedsValidation`, `ManifestLocation`,
`MandatoryAppFolderName`, `StagingLocation`, `InstallTags`.

Mapping to our contract (`docs/spec/providers.md`):

- `external_id` = `AppName`; `title` = `DisplayName`; `install` =
  `installed`, or `incomplete` when `bIsIncompleteInstall` or
  `bNeedsValidation`; `<base>` = `InstallLocation` (only if the folder
  exists, as in the Steam provider).
- Skip DLC (`MainGameAppName` differs from `AppName`) and Unreal Engine
  plugin manifests (Playnite filters on `AppCategories` containing
  `plugins` and on `CompatibleApps` starting with `UE_`; VERIFIED
  [EpicLibrary.cs](https://github.com/JosefNemec/PlayniteExtensions/blob/master/source/Libraries/EpicLibrary/EpicLibrary.cs)).
- `kind` = `game` for the rest. Whether the folder is a real game or a
  tool is a GUESS to be checked on the author's data.
- Epic Online Services anti-cheat, overlay: no flag in the manifest that
  I know of; leave "anti-cheat unknown", as for Steam.

Limits of this layer:

- **Owned but not installed games are not in any local file** I could
  find. They need the API (section 4).
- Cloud-save state, play time and art are not here either.
- EGL also keeps its login in `%LOCALAPPDATA%\EpicGamesLauncher\Saved\Config\Windows\GameUserSettings.ini`
  (VERIFIED: `egl.py` reads it, and `legendary auth --import` uses it and
  "logs you out of the Epic Launcher"). **The plugin must never read or
  copy that file.** Stealing the launcher's session is exactly the thing
  we promise not to do, and it breaks the user's launcher login.
- We never use `legendary egl-sync` (it writes into EGL's manifest
  folder; principle 4).

## 4. Authentication with legendary

- **What the user does** (VERIFIED, legendary README): run `legendary auth`;
  on prebuilt Windows `.exe` 0.20.14+ an embedded login window opens;
  otherwise a browser opens, the user logs in on epicgames.com and
  copies the `authorizationCode` from a JSON page into the terminal.
  Non-interactive form: `legendary auth --code <code>`.
- For Asobia: the plugin shows the login URL (host `www.epicgames.com/id/login`,
  VERIFIED in `egs.py`), the user logs in in their own browser and pastes
  the code into Asobia's window; the plugin runs `legendary auth --code`.
  No password ever passes through Asobia.
- **Where tokens live** (VERIFIED, `lfs/lgndry.py`, `core.py`):
  `user.json` inside legendary's config folder: `LEGENDARY_CONFIG_PATH`,
  else `$XDG_CONFIG_HOME/legendary`, else `~/.config/legendary` (on
  Windows that resolves under the user profile). It holds the OAuth
  answer, including the refresh token, in **plain JSON**. The code
  re-uses the session while 10 minutes remain, then the refresh token;
  when that fails it clears the file ("Stored credentials are no longer
  valid"). Expected refresh-token lifetime: not documented, GUESS weeks.
- **Isolation for Asobia:** set `LEGENDARY_CONFIG_PATH` to a folder inside
  Asobia's own data directory, so (a) the user's own legendary or Heroic
  config is untouched, (b) uninstalling Asobia removes the token,
  (c) the daemon can restrict the folder. The plugin must treat
  `user.json` like a secret: never in logs, never in snapshots, never in
  issue reports.
- **Impersonation:** the OAuth client id and secret in `egs.py` are the
  Epic launcher's own, and the user agent is `UELauncher/11.0.1-...`
  (VERIFIED). See section 9.
- **Network hosts legendary talks to** (VERIFIED in `api/egs.py` and
  `api/lgd.py`): `account-public-service-prod03.ol.epicgames.com`,
  `launcher-public-service-prod06.ol.epicgames.com`,
  `entitlement-public-service-prod08.ol.epicgames.com`,
  `catalog-public-service-prod06.ol.epicgames.com`,
  `ecommerceintegration-public-service-ecomprod02.ol.epicgames.com`,
  `datastorage-public-service-liveegs.live.use1a.on.epicgames.com`,
  `library-service.live.use1a.on.epicgames.com`,
  `launcher.store.epicgames.com`,
  `artifact-public-service-prod.beee.live.use1a.on.epicgames.com`, plus
  **`api.legendary.gl`** (the project's own server: version check and
  per-game "selective download" lists). The update check can be switched
  off with `disable_update_check = true` in `config.ini`; the plugin
  should do that so Asobia's "no unexpected network" promise holds.
  Download CDN hosts come from each game's manifest (`base_urls`); I did
  not list them (GUESS: several Epic and CDN-provider domains, so the
  permission is "downloads from hosts named in the manifest", to be
  decided with the author).

## 5. Listing and installing

All commands accept `--json` where it matters (VERIFIED, `cli.py` argument
parser): `list --json` (owned games, needs login and network),
`list-installed --json` (local), `info --json`, `status --json`,
`list-files --json`, `launch --json`.

- **Owned games:** `legendary list --json`. Fields are the `Game`
  object (`app_name`, `app_title`, metadata, DLC list). Games managed by a
  third-party launcher (EA app, Ubisoft Connect) appear too and need that
  launcher; show them as "not supported here" (0.21.0 added uplay launch
  support; out of scope).
- **Installed games:** `legendary list-installed --json`, or read
  `installed.json` in the config folder (VERIFIED fields: `app_name`,
  `install_path`, `title`, `version`, `executable`, `launch_parameters`,
  `can_run_offline`, `needs_verification`, `is_dlc`, `platform`,
  `install_size`, `save_path`, `egl_guid`). The file format is internal;
  prefer the CLI, fall back to the file only for a fast offline scan
  (GUESS: the format is stable, it has been for years).
- **Install:** `legendary install <app> --base-path <dir>` (aliases
  `download`, `update`, `repair`). Chunked downloads with delta updates
  from Epic's CDN; DLC and "install tags" (optional language packs) are
  supported. Progress is printed as text on stderr; I did not find a
  machine-readable progress mode (GUESS: the plugin parses the log
  lines, which is fragile; ask upstream or accept coarse progress).
- **Importing a game already installed by EGL:** `legendary import <app>
  <path>` requires a full verification pass. Not needed for launching:
  we can read EGL's `.item` for those games.
- **Update checks:** `legendary list-installed --check-updates` (VERIFIED
  flag: "Check for updates for installed games"; the plugin can also
  compare `info` output).

## 6. Launching

### With legendary, without the Epic launcher (the main path)

`legendary launch <app> --json` prints the launch parameters **without
starting the game** (VERIFIED: `cli.py` returns right after printing
`vars(params)`). The fields are `game_executable`, `game_directory`,
`working_directory`, `launch_command` (wrapper, wine; empty on Windows),
`environment`, `game_parameters`, `egl_parameters`, `user_parameters`,
`pre_launch_command`, `pre_launch_wait` (VERIFIED, `core.get_launch_parameters`).

- That maps onto our `LaunchStep::Spawn { exe, args, cwd }` for the game's
  own program. **Gap:** `Spawn` has no `env` field, and legendary's
  `environment` is needed on Linux (wine prefix) and for user-set
  variables; also `pre_launch_command` has no place in a one-step plan.
  See the summary's open questions.
- **Secret in the command line:** `egl_parameters` contains
  `-AUTH_PASSWORD=<exchange code>` (VERIFIED). That is a one-time
  exchange code fetched at launch time from Epic (`get_game_token`;
  lifetime not documented, I would guess minutes). Consequences:
  (a) ask for the plan right before launching, never cache or store it
  (the daemon's launch log must redact it), (b) it is visible to other
  processes of the same user in the process list for as long as the game
  runs (same exposure as legendary itself and EGL), (c) it needs the
  network at launch.
- **Offline:** `legendary launch <app> --offline` skips the token
  (VERIFIED). The README says most games run fine offline; a game's
  manifest says whether it may (`can_run_offline`; otherwise legendary
  warns). Games with online features, EOS login or anti-cheat will not
  work offline (GUESS). Offline mode makes the Epic layer usable on a
  plane or when Epic is down, and needs no token at all: the only layer
  that works without login if the game was installed by legendary or
  EGL.
- **Per-game extras** live in legendary's `config.ini` (VERIFIED in
  `core.py`): `[<app>.env]` variables, `wrapper`, `pre_launch_command`,
  `start_params`, `language`, `override_exe`, `no_wine`. The plugin can
  write these into its own isolated config folder instead of inventing
  new fields.
- **Process tracking:** the game process is the child; EOS and the
  launcher helper do not stay behind when EGL is not used. `ProcessTree`
  tracking fits. Wrapper EXE support (0.21.1) exists for titles that
  expect `EpicGamesLauncher.exe` as parent (Rockstar titles; VERIFIED in
  the 0.21.1 notes); GUESS: such titles need special handling.

### With the Epic launcher

`com.epicgames.launcher://apps/<namespace>%3A<catalogItemId>%3A<appName>?action=launch&silent=true`
(REPORTED: Epic's protocol-activation page, quoted by a search result; the
page itself did not load for me; the short form with only the app name
is deprecated per [r2modman #1973](https://github.com/ebkr/r2modmanPlus/issues/1973)).
`silent=true` is only a hint, the launcher may still show UI. This maps
onto the planned `OpenUri` step. It needs EGL installed and logged in,
starts a heavy process tree (the launcher stays), and passes no custom
arguments (GUESS). Use it only as a fallback when legendary is not
set up.

### EOS overlay and clean launch

- Without EGL, no overlay is injected unless it is installed and enabled:
  `legendary eos-overlay install|enable|disable|remove|info`. On Windows
  `enable` writes `HKCU\SOFTWARE\Epic Games\EOS\OverlayPath` and adds Vulkan
  implicit layer entries under `HKCU\SOFTWARE\Khronos\Vulkan\ImplicitLayers`
  (VERIFIED, `lfs/eos.py`). **Asobia should not call `enable`** (it writes
  outside our own folders). Not using it is the "clean launch" we want.
  That a game then shows no overlay is my inference from the code (GUESS).
- With EGL installed, its overlay is registered as a Vulkan implicit layer
  (REPORTED, loader logs on Steam forums). Per-game opt-out through the
  layer's `disable_environment` variable, believed to be
  `EOS_OVERLAY_DISABLE_VULKAN_WIN64` (REPORTED by one forum post; not
  confirmed in Epic docs; the Vulkan loader rule that a non-empty
  `disable_environment` value disables an implicit layer is VERIFIED in
  [Vulkan-Loader docs](https://github.com/KhronosGroup/Vulkan-Loader/blob/main/docs/LoaderLayerInterface.md)).
  Setting an environment variable for the game process is allowed under
  principle 4. The AGENTS.md idea says the EOS layer is enabled only when
  `EOS_OVERLAY_ENABLE_VULKAN_WIN64=1`; the forum evidence agrees
  (`enable_environment`), so not setting it should also work (GUESS).

## 7. Cloud saves

- Legendary syncs with Epic's cloud, "compatible with EGL" (README;
  VERIFIED): `sync-saves`, `download-saves`, `list-saves`, `clean-saves`.
  Host: the `datastorage-public-service` above.
- The save folder comes from the game's metadata (`CloudSaveFolder`,
  with `{appdata}`-style variables expanded; VERIFIED `core.get_save_path`).
  After install the first `sync-saves` asks the user to confirm the path;
  `--accept-path` skips the question (flags: `--skip-upload`,
  `--skip-download`, `--force-upload`, `--force-download`, `--save-path`).
- Conflict policy is timestamp-based with a prompt on conflict (README;
  code path not read in detail; GUESS).
- **Fit with Asobia's pillar 3:** the snapshot before launch is ours and
  must come first. Suggested order: Asobia takes its snapshot, then
  `sync-saves --skip-upload` (download newer cloud data), launch, then
  after exit `sync-saves --skip-download`. Make this a per-game switch
  and default it off, because Epic's cloud can overwrite local data and
  our rollback must still work (open question to the author).
- Epic save paths are also in the ludusavi manifest, so the layered
  "where are the saves" search (AGENTS: store data, then ludusavi) works
  without the cloud step.

## 8. Linux

- Legendary runs Windows games through wine (`--wine`, `--wine-prefix`;
  config keys above) and can use umu with Proton; 0.21.1 fixed this when
  legendary runs inside Flatpak (VERIFIED, release notes). Heroic adds
  Proton management.
- For Asobia the Linux path maps to the planned `BrokeredTool` step, and
  the prefix location becomes a save root. Out of scope until the core
  has a Linux client; the plugin should keep wine settings only in
  `config.ini` so nothing needs redoing.
- EGL's own manifest folder inside a wine prefix is what
  `legendary egl-sync --egl-wine-prefix` reads; we do not use it.

## 9. Legal and terms-of-service risk

- **Legendary uses the Epic launcher's own OAuth client id and secret**
  and presents itself as the launcher (VERIFIED, `api/egs.py`). Epic
  could revoke or rotate that client at any time; every Epic plugin
  would break until legendary adapts. Likelihood: the repository dates from March 2020
  (VERIFIED, GitHub API `created_at`), and in my search I found **no documented ban of an
  account for using legendary or Heroic**. Heroic's FAQ says it is
  "unlikely" that you will get banned (VERIFIED,
  [FAQ](https://heroicgameslauncher.com/faq)); it also warns that cheating
  and terms violations per game can lead to bans, and that some games
  may ban for running on unsupported systems (Wine).
- **Epic's Terms of Service (updated 2025-10-20):** I could not read the
  PDF text (compressed streams); a search snippet says there is no clause
  naming third-party launchers and that "Cheats" on the device can lead
  to suspension ([EULA PDF](https://cdn1.epicgames.com/eulatracking-download/epicgames_tos/en/v2/r1/45d4dd9e67fab2855ba409cd77569499.pdf)).
  **Not verified: the clauses on reverse engineering and unauthorised
  access. Someone must read them before we ship** (open question).
- Anti-cheat titles (Easy Anti-Cheat via EOS) are the highest-risk
  category: Heroic says online play works on Windows (REPORTED), but we
  add our own wrapper around the launch. Mark such games "launched
  through a third-party tool" in the UI and let the user choose.
- Our own side: we do not bypass DRM (Epic games are mostly DRM-free
  at the file level and use the exchange-code check; legendary performs
  the normal check), we do not patch EGL, and we ship no piracy
  component. Principles 3 and 4 hold.

## 10. Licenses and what Asobia may ship

- legendary, Heroic's fork and Heroic itself are **GPL-3.0**. Running the
  `.exe` as a separate process is "mere aggregation" (FSF FAQ:
  [MereAggregation](https://www.gnu.org/licenses/gpl-faq.html#MereAggregation)),
  and AGENTS.md already allows it. Never link, embed or copy its source,
  and never copy Heroic's TypeScript.
- **We may ship** `legendary_windows_x64.exe` unchanged inside the
  plugin's folder, with the GPL-3.0 text, the exact version and a link to
  the matching source (tag `0.21.1`). **Better:** do not bundle; the
  plugin offers "download legendary 0.21.1 from the GitHub release" with a
  pinned SHA-256, after an explicit user "yes" (downloads need
  permission). A pinned hash also stops a swapped binary.
- The plugin itself (our code: JSON glue) stays `MIT OR Apache-2.0` and
  is **not** a derivative of legendary: it calls a CLI and parses JSON.
  Copying legendary's source into the plugin would make it GPL; not
  planned.
- Playnite's extensions (Epic, GOG, Amazon, Xbox libraries) are **MIT**
  ([PlayniteExtensions](https://github.com/JosefNemec/PlayniteExtensions),
  VERIFIED via API) and are good, legally safe references for local file
  formats. Playnite itself is MIT as well.
- A pure-Rust reimplementation of the Epic protocol is possible in
  principle (the API is private and only known through legendary's GPL
  source) but I would not do it: reading GPL source and rewriting it is
  a derivative-work risk, and the protocol moves.

## 11. What the plugin would need from the host

Details are in `store-plugins-summary.md`. In short for Epic: read
`%PROGRAMDATA%\Epic\...`; run one named executable with arguments and its
own config folder; HTTPS to Epic hosts and the CDN; a place for a secret
(`user.json`); optionally open the login URL in the user's browser.

## 12. Not checked

- Nothing was run: I did not execute legendary, and I did not log in to
  Epic. All behavior comes from reading source and docs.
- No real `.item` or `LauncherInstalled.dat` file was inspected; the
  field list is from legendary's parser.
- Epic ToS clauses (section 9), protocol-activation page (section 6),
  CDN host list (section 4), token lifetimes, exact flag names marked
  GUESS.
