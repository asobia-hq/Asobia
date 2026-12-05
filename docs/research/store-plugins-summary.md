# Store plugins: summary and recommendation (2026-12-05)

Summary of `epic-games-plugin.md`, `gog-plugin.md`, `amazon-plugin.md` and
`xbox-gamepass.md`. Read those for sources and the VERIFIED / REPORTED /
GUESS marks; this page repeats only what drives decisions. Research only;
nothing here was run against a real store account.

## 1. The big idea: two layers per store

Every store splits cleanly into:

- **Layer A, installed games, read-only, no account, no network.** Read the
  store client's (or the game's own) local files and launch the game
  directly or through the official shell mechanism. Fits the existing
  `HostApi` almost as it is (files and registry), carries no secrets, and
  needs **no GPL program**, so it can be `MIT OR Apache-2.0` and bundled.
- **Layer B, account features, needs login.** Owned-but-not-installed
  list, install, update, cloud saves. Needs a third-party CLI (GPL-3.0),
  network access to the store, a place for tokens, and carries the terms
  of service risk (impersonating the official client).

Recommendation: **build layer A for all stores first**, ship it, and add
layer B per store after the host API for executables, network and secrets
exists and the author has read the terms.

| Store | Layer A source | Layer B tool | Tool license | Tool last release |
|---|---|---|---|---|
| GOG | registry `GOG.com\Games`, uninstall keys, `goggame-<id>.info` | gogdl (Heroic fork) | GPL-3.0 | v1.4.1, 2026-11-30 |
| Epic | EGL `Manifests\*.item` (needs the Epic launcher installed) | legendary | GPL-3.0 | 0.21.1, 2026-09-08 (Heroic's fork 0.20.43, 2026-04-22) |
| Xbox / Game Pass | `.GamingRoot` folders and installed packages | none (Microsoft APIs only) | n/a | n/a |
| Amazon | Amazon Games app's `GameInstallInfo.sqlite` and `fuel.json` | nile | GPL-3.0 | v1.2.0, 2026-03-03 |

## 2. Recommended order

1. **GOG layer A.** Easiest, DRM-free, no secret in the launch line, no
   GPL, lowest legal risk. Proves the "plugin as separate process" path
   with real data. Needs `read_registry` that lists subkeys.
2. **Epic layer A** (read EGL manifests), then **Epic layer B** with
   legendary. Largest user base and the most mature tool; layer B is the
   first one that forces the host API to grow (run program, network,
   secret, launch secret redaction).
3. **Xbox / Game Pass layer A.** Cheap in code once a "list packages" host
   call and an `ActivateApp` launch step exist; lowest terms risk, but
   saves are awkward (opaque `wgs` containers, Microsoft cloud sync) and
   tracking needs a new method.
4. **GOG layer B** (gogdl), after deciding who writes the library-list
   HTTP client (gogdl has no list command).
5. **Amazon layers A then B** last: smallest tool, one maintainer, a store
   that was restructured twice since October 2025, a proprietary SDK
   download, and cloud saves unavailable.

Order between 2 and 3 is a judgment call: if the author prefers "no
third-party program at all" first, put Xbox before Epic layer B.

## 3. What each plugin needs from the host API

Today's `HostApi` (see `docs/spec/providers.md`): `os`, `known_dir`,
`stat`, `list_dir`, `read_file` (size-limited), `read_registry` (one
value). No write, no network, no execute.

Legend: **have** = exists; **new** = needs adding; **launch** = belongs in
the launch pipeline, not in `HostApi`.

### Files and registry (layer A)

| Plugin | Reads | Status |
|---|---|---|
| GOG | `HKLM\SOFTWARE\WOW6432Node\GOG.com\Games\*` and `...\Uninstall\<id>_is1` values; `goggame-<id>.info` and `.id` in install folders | registry value read: have; **subkey enumeration: new**; files: have (`ReadStoreFolders`, paths from registry) |
| Epic | `%PROGRAMDATA%\Epic\EpicGamesLauncher\Data\Manifests\*.item`; optionally `%PROGRAMDATA%\Epic\UnrealEngineLauncher\LauncherInstalled.dat`; uninstall key "Epic Games Launcher" | files: have; `known_dir` for ProgramData: **new value** (today: home, Program Files); subkey enumeration: **new** |
| Amazon | `%LOCALAPPDATA%\Amazon Games\Data\Games\Sql\GameInstallInfo.sqlite`; `fuel.json` in game folders | **new**: read a SQLite file safely. A live database may be locked or in WAL mode. Cheapest: the host copies it to a temp file under the daemon's data folder (size-limited) and the plugin reads the copy through the existing `read_file` and its own SQLite parser, or a host call `query_sqlite_ro(path, fixed queries)`. Never open `secure.sqlite` |
| Xbox | `.GamingRoot` at each drive root, `<root>\<Game>\Content\MicrosoftGame.config` and `appxmanifest.xml` | files: have (check that the host's reparse-point rule does not reject real `XboxGames` folders: **test**) |
| Xbox | installed packages of the current user | **new**: `list_app_packages()` (read-only; Windows `PackageManager` or `GetPackagesByPackageFamily`, GUESS which) |

Saves: all four expose `save_roots`-style values (`<base>`, `<storeGameId>`,
the Xbox `<HexXuid>_<Scid>` folders), so the saves engine works as for
Steam (`docs/spec/save-paths.md`). Not designed here.

### Executables (layer B and Xbox launch)

| Plugin | Program | When | Notes |
|---|---|---|---|
| Epic | `legendary` 0.21.x (`.exe`, about 17 MB) | list, install, update, launch parameters, auth, save sync | own config folder via `LEGENDARY_CONFIG_PATH`; set `disable_update_check = true` |
| GOG | `gogdl` 1.4.x (about 12 MB) | auth, install, update, save sync | token file via `--auth-config-path` |
| Amazon | `nile` 1.2.x (about 12 MB) | auth, library, install, update, launch dry run | own config folder via `NILE_CONFIG_PATH`; it downloads Amazon's SDK |
| Xbox | no program; activation API call | launch | **launch**, not `HostApi` |

Each program: pinned version and SHA-256, fetched on the user's "yes" (a
download needs permission), stored in the plugin's own folder, started
without a shell, with an argument list (never one string), a working
directory, a **fixed environment** (not the daemon's), a timeout and an
output size cap.

### Network (layer B only)

| Plugin | Hosts (details in each doc) |
|---|---|
| Epic | `*.ol.epicgames.com` services listed in the Epic doc, `launcher.store.epicgames.com`, `library-service.live.use1a.on.epicgames.com`, `datastorage-...epicgames.com`, plus **download CDN hosts named in each game's manifest** (not enumerated: needs a decision); `api.legendary.gl` only if the update check is left on (recommend off) |
| GOG | `auth.gog.com`, `embed.gog.com`, `api.gog.com`, `content-system.gog.com`, `gog-cdn-fastly.gog.com`, `cloudstorage.gog.com`, `galaxy-library.gog.com`, `remote-config.gog.com`, `gamesdb.gog.com`, `gameplay.gog.com`, `users.gog.com`, `images.gog-statics.com` |
| Amazon | `amazon.com`, `api.amazon.com`, `gaming.amazon.com`, `sds.amazon.com` plus CDN hosts from manifests |
| Xbox | none |

Network is made by the third-party program, not by the plugin, so the host
cannot enforce a per-host allowlist on it unless it sandboxes the child
process. **Open question:** do we promise a per-host allowlist (needs a
network sandbox or proxy for child processes, large work) or only a
declared list shown to the user (cheap, honest, weaker)?

### Secrets and state

- A **private per-plugin folder** inside the daemon's data directory,
  for the tools' config and tokens. All three tools store tokens in
  plain JSON (Epic `user.json`, GOG `auth.json`) or reversible
  obfuscation (nile). Treat as secrets: restricted ACLs, excluded from
  snapshots, logs, diagnostics and issue reports.
- Stronger option: the daemon keeps tokens in Windows Credential Manager
  / DPAPI and gives the tool a temporary file. Not possible without
  patching the tools' storage; decide later (GUESS: an unprotected file
  in a private folder is what Heroic and the tools do today).

### Launch plan (`docs/spec/providers.md`, "The launch plan")

| Need | Which plugin | Gap |
|---|---|---|
| `Spawn` with exe, args, cwd | GOG A, Epic B, Amazon | exists |
| **Environment variables** for the child | Amazon (5 variables required), Epic (wine prefix, user `[app.env]`), any "clean launch" (disable overlay layers) | **`Spawn` has no `env`**: add `env: Vec<(String,String)>` with an allowlist and redaction rules |
| **Secret in args** | Epic online launch (`-AUTH_PASSWORD=<exchange code>`) | plan is produced right before launch, never stored; launch log and diagnostics must redact; the plan must not go through the persistent database |
| `pre_launch_command` | Epic config (rare) | one-step plans cannot express it; ignore at first |
| `ActivateApp { aumid, args }` | Xbox | planned, not built; returns a pid |
| `OpenUri` | Epic via launcher (fallback) | planned, not built |
| `BrokeredTool` | Linux wine/umu paths | planned, not built; Linux is out of scope for v0.1 |
| Tracking | Xbox: not our child, so no Job Object | use `InstallDir` tracking (exists) or the pid from activation; to design |

### Other host features

- **Open a URL in the user's browser** for login pages (all three).
- **Receive a pasted code or URL** from the window and hand it to the
  plugin (same UI path for Epic, GOG and Amazon).
- **Long-running install with progress:** tools print text progress;
  parsing is fragile. Ask the maintainers for a JSON progress mode or
  accept coarse progress ("downloading").
- **Cloud-save ordering** (our snapshot first) is a core rule, not plugin
  logic; see the open questions.

## 4. Permissions list per plugin (for the "Sources" screen)

- **GOG A:** read registry `GOG.com`; read game folders.
- **Epic A:** read `ProgramData\Epic`; read game folders.
- **Xbox A:** read the `.GamingRoot` files and `Content` folders; list the
  user's installed app packages; start an installed app.
- **Amazon A:** read `%LOCALAPPDATA%\Amazon Games\Data\Games\Sql`
  (copy); read game folders.
- **Epic B, GOG B, Amazon B:** all of the above plus: run the named
  tool; talk to the listed hosts through that tool; keep a login token in
  Asobia's data folder; download the tool once.

## 5. Legal summary

| Store | Third-party client risk | Evidence | Remaining unknown |
|---|---|---|---|
| Xbox | Lowest: official APIs | n/a | Microsoft terms for third-party launchers not read |
| GOG | Low | DRM-free; Heroic FAQ says a ban is unlikely; client id of Galaxy is used | GOG terms not read |
| Epic | Low to medium | legendary has run since March 2020 with no documented bans; it presents the launcher's own OAuth client; EAC online titles are the risky group | Epic ToS clauses on unauthorized access and reverse engineering not read |
| Amazon | Medium | registers a new device on the user's Amazon account posing as the Amazon Games app; proprietary SDK downloaded at run time; few users, little evidence | Amazon terms and SDK license not read |

None of the plugins bypasses DRM, patches a store client or includes any
piracy component (principles 3 and 4). All third-party programs are GPL-3.0
and are run as separate executables, not linked or copied (AGENTS.md,
license section). Our plugin code stays `MIT OR Apache-2.0`.

**Never do** (any store): read the store client's login or token files
(Epic `GameUserSettings.ini`, GOG Galaxy and Amazon `secure.sqlite`),
run `legendary egl-sync` or `eos-overlay enable` (they write into other
clients' folders and the registry), or copy Heroic's TypeScript.

## 6. Open questions for the author

1. **Order:** do you agree with "layer A for all stores first, then layer
   B"? Specifically: is shipping Xbox before Epic's account layer fine?
2. **Third-party programs:** bundle unmodified GPL executables inside the
   plugin (simple for users, license duties: text, version, source
   link), or download pinned releases on first use after a "yes"
   (my preference)? Or ask users to install them themselves (worst UX,
   zero shipping duty)?
3. **GOG library list:** write our own small HTTP client from the public
   endpoint list (about 100 lines, no Heroic code copied), or leave
   "owned, not installed" out of v1?
4. **Terms of service:** will you read Epic's, GOG's and Amazon's terms
   (I could not read Epic's PDF and did not find the others)? Are you
   comfortable shipping layer B for Epic and Amazon given they use the
   official clients' identities? A middle road: ship layer B as an
   opt-in with a plain-language warning, off by default.
5. **Cloud saves vs our snapshots:** default off per game, ordering "our
   snapshot, then store sync" (my proposal), or never touch store cloud
   sync at all in v0.1?
6. **Network promise:** per-host allowlist enforced (needs sandboxing of
   child programs) or a declared list shown to the user?
7. **Launch plan:** add `env` to `Spawn` now? Redaction of secrets in
   launch logs as a core rule?
8. **Xbox saves:** snapshot `wgs` containers read-only and allow restore
   only with strict conditions, or snapshot only (no restore) until tested
   on a real Game Pass install?
9. **Test accounts:** layer B needs real accounts (free games exist on
   Epic, GOG and Amazon) and a Game Pass subscription for Xbox testing.
   Who provides free test accounts for the Asobia identity?
10. **Third-party launcher games** (EA app, Ubisoft Connect) show up in
    Epic's list: show them as "managed elsewhere" and not launchable, or
    leave them out?

## 7. Not verified in this research

Nothing was executed. No store login, no real manifest, database or
registry key was read; every format comes from tool source code, official
docs and other projects. Details of what is guessed are marked in each
document. The riskiest guesses: the `.GamingRoot` and Gaming Services
registry layouts (Xbox), the Galaxy database schema, Amazon table
columns, Epic's token and exchange-code lifetimes, and whether package
activation passes the caller's environment to a game.
