# Amazon Games plugin (research, 2026-12-05)

How an Asobia plugin could list, install, update and launch games from
the Amazon Games store (Prime Gaming claims and purchases), with and
without the Amazon Games app. Research only; no code.

Legend: **VERIFIED** = I read the source or the primary page myself.
**REPORTED** = secondary source, not checked on a real machine.
**GUESS** = my inference.

## 1. Verdict

- **Feasible but the weakest of the three "open" stores**: one small
  community tool (`nile`), one maintainer, last release in March 2026,
  and the store around it is shrinking and being renamed.
- The **installed-games layer works without any tool**, read-only, if the
  Amazon Games app is installed (a SQLite file plus `fuel.json` in each
  game folder). The **account layer** (owned list, install, update) needs
  `nile` (GPL-3.0) and a login.
- Games need a few environment variables and Amazon's own SDK files to
  start, which nile prepares by downloading **Amazon's proprietary SDK
  installer at run time** (section 6). We must never redistribute that.
- Recommended: build it last of the four, after Epic and GOG, and treat
  it as "installed games first".

## 2. The tool, and the store around it

| Item | Status | Source |
|---|---|---|
| nile (`imLinguin/nile`, "Unofficial Amazon Games client") | GPL-3.0. Last release **v1.2.0 on 2026-03-03** (before that v1.1.2 on 2024-09-10). Last commit 2026-10-29 ("ci: add webview dep back"). About 360 stars, created 2022-03-03. Python; Windows, Linux, macOS binaries (about 12 MB on Windows) in the release assets. | VERIFIED: GitHub API, 2026-12-05 |
| Heroic uses nile | Heroic 2.22.1 updated nile to 1.2.0; 3.0.0 beta 2 (2026-12-05) fixed Amazon login when the nile session was stale | VERIFIED: [Heroic releases](https://github.com/Heroic-Games-Launcher/HeroicGamesLauncher/releases) |
| nile README | "Might not work: online games that use FuelPump (I don't have any game like that to test)" | VERIFIED: README in the repo |
| Amazon Games app (Windows) | still handing out Prime games in late 2026 (a December 2026 article says so; REPORTED) | search result, not a primary source |
| Prime Gaming and Luna | Prime Gaming was folded into Amazon Luna (October 2025); since **2026-04-10** Luna no longer sells games or third-party subscriptions, and games bought through Luna were removed on 2026-06-10 (REPORTED: [VGC](https://www.videogameschronicle.com/news/amazon-luna-has-stopped-offering-individual-games-and-subscriptions-from-third-party-stores/), [TheGamer](https://www.thegamer.com/amazon-luna-discontinued-store-services-ended/)). Monthly Prime free games still go through the Amazon Games app (REPORTED). | secondary |

Risk summary: the store has had two big restructurings in 14 months; the
only client library depends on one person. Plan for the plugin to
disappear or break and to degrade to "installed games only".

## 3. Local layer: installed games without any tool (read-only)

If the **Amazon Games app** is installed (REPORTED, Playnite's plugin
[AmazonGamesLibrary.cs](https://github.com/JosefNemec/PlayniteExtensions/blob/master/source/Libraries/AmazonGamesLibrary/AmazonGamesLibrary.cs),
MIT, VERIFIED by reading the file):

- `%LOCALAPPDATA%\Amazon Games\Data\Games\Sql\GameInstallInfo.sqlite`,
  opened read-only. Table `DbSet` with `Id` (like
  `amzn1.adg.product.<uuid>`), `ProductTitle`, `InstallDirectory`,
  `Installed` (REPORTED by a search result summarizing
  [Vortex's detection docs](https://modding.wiki/en/vortex/developer/game-detection)
  and another project; Playnite confirms the file, the read-only open
  and the `InstallDirectory` column in its source).
- Playnite skips rows whose `InstallDirectory` does not exist (VERIFIED).
- Default library folder: `C:\Amazon Games\Library\<Game>` (example from
  Vortex docs; REPORTED).
- Other databases next to it: `GameProductInfo.sqlite`,
  `GameUserInteractionsInfo.sqlite`, `GameInstallMetadataInfo.sqlite`,
  `secure.sqlite`, `Entitlements.sqlite` (REPORTED). **`secure.sqlite`
  is presumably credential storage: never open it.** The plugin must
  not read anything it does not strictly need.
- **Per-game launch description:** `fuel.json` in the game folder, JSON5
  (nile parses it with `json5`; VERIFIED): `SchemaVersion`,
  `Main.Command` (relative exe path, backslashes), `Main.Args`,
  `Main.WorkingSubdirOverride`. Playnite builds the launch from the same
  file (VERIFIED).
- Playnite launches either `amazon-games://play/<id>` (through the app)
  or the exe from `fuel.json` directly (VERIFIED, lines in
  `AmazonGamesLibrary.cs`).
- Without the Amazon app (a game installed by nile): nile's
  `installed.json` in its config folder (section 5), and `fuel.json` in
  the folder. Same format.

Mapping to the contract: `external_id` = the `amzn1.adg.product.<uuid>`
id (this is the entitlement/product id; nile uses `self.game['id']` as
`AMAZON_GAMES_FUEL_ENTITLEMENT_ID`; VERIFIED), `title` =
`ProductTitle`, `install` = `installed` when the directory and the
`Main.Command` exe exist, `<base>` = install directory.

## 4. Authentication (account layer)

- **Flow** (VERIFIED, nile `api/authorization.py`): a device registration
  with PKCE. Nile generates a code verifier and a device serial, builds an
  `https://amazon.com/ap/signin?...` URL (OpenID, scope `device_auth_access`,
  `client_id=device:<hex of serial#A2UMVHOX7UP4V7>`,
  `assoc_handle=amzn_sonic_games_launcher`), the user logs in, the
  browser lands on `https://www.amazon.com/?openid.assoc_handle=...`
  with an authorization code, and `nile register --code ... --client-id
  ... --code-verifier ... --serial ...` registers the device.
  `nile auth --login --non-interactive` prints the URL and parameters as
  JSON for exactly this kind of use (VERIFIED, `arguments.py`).
- This **registers a new "device" on the user's Amazon account**, posing as
  the Amazon Games app's device type (`A2UMVHOX7UP4V7` in code). The user
  may see it in their Amazon devices list; deregistration is
  `nile auth --logout` (VERIFIED). Warn the user.
- **Token storage** (VERIFIED, `config.py`, `authorization.py`): folder
  `NILE_CONFIG_PATH` or `XDG_CONFIG_HOME` or the platform's roaming
  config dir (on Windows `%APPDATA%\nile`), JSON files. The user data
  (tokens) is **obfuscated, not secure**: AES with a key derived from the
  account's user id (`sha256(user_id)`), which is also stored in the
  same folder. Treat it as plaintext. Isolate the folder under
  Asobia's data directory by setting `NILE_CONFIG_PATH`.
- **Hosts** (VERIFIED, `constants.py` and `api/*.py`): `www.amazon.com`
  and `amazon.com` (sign-in), `api.amazon.com` (device tokens),
  `gaming.amazon.com` (GraphQL, distribution v2, entitlements),
  `sds.amazon.com` (software distribution: downloads and patches), plus
  Amazon's CDN hosts named in manifests (not listed).

## 5. Library, install, update, launch (account layer)

Nile commands (VERIFIED, `arguments.py`): `auth`, `register`,
`library list|sync [--json] [--installed]`, `install|update|verify <id>
[--base-path|--path] [--info --json]`, `list-updates --json`, `launch <id>
[--json]`, `uninstall`, `import`.

- **Owned list:** `nile library sync` then `nile library list --json`.
  Sync calls `GetEntitlements` on `gaming.amazon.com` (VERIFIED), with a
  stored sync point. `Twitch:FuelEntitlement` is the product line that
  Playnite also uses to pick games out of the entitlements (VERIFIED).
- **Install/update/verify:** `nile install <id> --base-path <dir>`;
  download via SDS manifests and patches (VERIFIED: `GetGameDownload`,
  `GetPatches`, `GetLiveVersionIds`). A binary protobuf manifest format
  (`proto/sds_proto2_pb2.py`) and zstandard are used. Progress is
  console text (GUESS: parse like the others).
- **Launch** (VERIFIED, `utils/launch.py`): nile reads `fuel.json`,
  sets these environment variables and runs `Main.Command` (with wine on
  Linux):
  `FUEL_DIR`, `AMAZON_GAMES_SDK_PATH`,
  `AMAZON_GAMES_FUEL_ENTITLEMENT_ID`, `AMAZON_GAMES_FUEL_PRODUCT_SKU`,
  `AMAZON_GAMES_FUEL_DISPLAY_NAME`. `nile launch --json` prints the
  command instead of running it (dry run; VERIFIED in `arguments.py` and
  `launch.py`: `self.dryrun = arguments.json`). That again calls for an
  `env` field in the launch plan (see the summary).
- **Offline:** installed games start offline if their SDK checks allow;
  untested (GUESS). The Amazon app's own `amazon-games://play/<id>`
  needs the app running and logged in.
- **Anti-cheat and online games:** nile itself says FuelPump titles may
  not work. Everything beyond single-player is uncertain.

## 6. Amazon's SDK download (a legal point)

Nile fetches **Amazon Games Services**, a proprietary Amazon component
(folders `Amazon Games Services\Legacy` and `AmazonGamesSDK`), from
`https://gaming.amazon.com/api/distribution/v2/public/download/channel/<id>`
into its own config folder (VERIFIED, `api/self_update.py` and the
`sdk_path` code in `launch.py`). Consequences:

- We **must not bundle or redistribute** it; the plugin lets nile fetch
  it from Amazon on first use, after the user agrees (a download needs
  explicit permission anyway). Amazon's license for that package was not
  read (open question).
- The SDK path must be passed through the environment (above), so the
  plugin has to create and own that folder, inside Asobia's data
  directory.

## 7. Cloud saves

Nile has **no save-sync command** (VERIFIED: not in `arguments.py`). I
found no documented Amazon Games cloud-save API. Games with their own
service (Steam Cloud style through the Amazon SDK) are unknown; do not
promise cloud saves. Use the local snapshot engine and the ludusavi
manifest (Amazon entries exist in it, GUESS: not checked) to find save
folders.

## 8. Linux

Nile supports wine/proton, `--bottle` for Bottles, and ScummVM for some
games (`get_scummvm_command` in `launch.py`; VERIFIED). Same
`BrokeredTool` and env questions as Epic. Out of scope for v0.1.

## 9. Legal and terms-of-service risk

- **Higher than GOG, similar to Epic:** register-as-device against a
  private API, Amazon's SDK is proprietary, and the consumer terms
  were not read. No report of account actions against nile users found,
  but my search was shallow and nile has few users. Amazon is also
  restructuring this business, so terms may change.
- No DRM bypass: games run with Amazon's own SDK and entitlement
  variables. Principle 4 holds as long as we do not touch the Amazon
  Games app's files other than reading `GameInstallInfo.sqlite`.

## 10. Licenses and what Asobia may ship

- nile: **GPL-3.0** (VERIFIED: `LICENSE.md`). Separate process only,
  unmodified, with license text and a link to the matching source, or
  better downloaded on user consent with a pinned hash.
- The local layer (SQLite read, `fuel.json`) needs no GPL code and can be
  bundled under `MIT OR Apache-2.0`. Playnite's Amazon plugin is MIT and
  usable as reference.
- Amazon Games Services SDK: proprietary, never ship, never copy.

## 11. What the plugin would need from the host

See `store-plugins-summary.md`. For Amazon: read a SQLite file under
`%LOCALAPPDATA%\Amazon Games` (read-only; the host must provide a way,
see the summary: `read_file` with a size limit is not enough for a live
SQLite file in WAL mode), read install folders, run `nile`, HTTPS to the
hosts in section 4, environment variables for the game.

## 12. Not checked

- Nothing was run; no Amazon login; no real `GameInstallInfo.sqlite`
  opened. Table and column names are from Playnite's source and search
  results.
- Amazon's terms and SDK license, behavior offline, whether the tool still
  works with the 2026 Prime/Luna changes, cloud saves.
