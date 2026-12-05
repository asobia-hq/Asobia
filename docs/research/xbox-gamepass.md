# Xbox app and PC Game Pass (research, 2026-12-05)

What is realistically possible for Xbox app / Microsoft Store PC games
and Game Pass titles, **without patching or bypassing anything**:
listing installed games, launching them, finding and protecting their
saves. Research only; no code. Windows only (the Xbox app does not exist
elsewhere).

Legend: **VERIFIED** = I read the primary page or source myself.
**REPORTED** = secondary source (blog, issue, PR), not checked on a real
machine. **GUESS** = my inference.

## 1. Verdict

- **Listing installed games: yes, read-only, no account.** Two cross-checked
  sources: the per-drive gaming root folders and the user's installed
  packages (sections 3 and 4).
- **Launching: yes, through the shell's application activation**, not by
  starting the game's exe (section 5). The game process is not our child,
  so tracking needs a different method than a Job Object (section 5).
- **Saves: partly.** Many titles keep saves in an opaque container
  format that only the game and Gaming Services understand; we can back up
  the whole folder (and restore it only under strict conditions), not
  interpret it (section 7). Cloud sync is Microsoft's and can overwrite
  our restore (section 8).
- **Owned but not installed games: not realistic.** It needs a Microsoft
  account sign-in against Xbox/Store services with no public API for
  third parties; Playnite does it with a web login (REPORTED). Skip in v1.
- **Install, update, repair: not possible** from a third party without
  the Xbox app; the plugin can only open the Store page
  (`ms-windows-store://pdp/?PFN=<family>` or `?ProductId=...`, REPORTED
  in irori's PR) or open the Xbox app.
- No third-party CLI or library to ship: everything is Windows APIs and
  files. **No GPL component involved.**

## 2. Terms: the moving parts

- **Package family name (PFN):** `<Name>_<publisherId>`, e.g.
  `Microsoft.MinecraftUWP_8wekyb3d8bbwe` (REPORTED example).
- **AUMID** (application user model id): `<PFN>!<AppId>`. `AppId` is
  declared in the package's `AppxManifest.xml` and is **not** always
  `Game` (one launcher notes `Launcher` for a title; REPORTED).
- **GDK games** (Xbox app / PC Game Pass, newer): a `MicrosoftGame.config`
  file ([Microsoft docs](https://learn.microsoft.com/en-us/gaming/gdk/docs/features/common/game-config/microsoftgameconfig-overview))
  sits next to a generated `appxmanifest.xml` under `<root>\<Game>\Content\`.
  **UWP games** (older Store games) live under `C:\Program Files\WindowsApps`.
- **Gaming Services** (`gamingservices.exe`) does licensing and cloud
  saves for GDK games; the **Xbox app** (`Microsoft.GamingApp_8wekyb3d8bbwe`,
  VERIFIED constant in Playnite's Xbox plugin) is its UI.

## 3. Listing source A: gaming roots (read-only files)

REPORTED by several independent projects (irori PR #70, a Frameledger PR,
LANcast PR, and the [`.GamingRoot` explainer](https://www.tldevtech.com/what-is-the-gamingroot-file-in-windows/)):

- Each drive has a hidden **`.GamingRoot`** file at its root: a binary
  header (`RGBX`), a count, then UTF-16 folder names (usually
  `XboxGames`). Parsing details are from the explainer; I did not
  decode a real file.
- Games sit at `<drive>:\<folder>\<Game>\Content\` with
  `MicrosoftGame.config` (display name, executable id) and
  `appxmanifest.xml` (identity: `Name`, `Publisher`, applications and
  their ids).
- Titles are sometimes `ms-resource:` references; resolving them needs
  Windows' resource cache (`MrtCache`) or a fallback to the folder name
  (REPORTED, two projects).
- The PFN is computed from `Identity Name` and `Publisher` (SHA-256 of
  the publisher, Crockford base32; checked against `8wekyb3d8bbwe`;
  REPORTED by irori). Better: ask Windows, section 4.
- XML parsing must forbid DTDs and entity expansion (folder contents are
  under the user's or a game's control; matches how we treat VDF).
- Good: no network, no admin, works even if the Xbox app is closed.
  Weakness: games installed to `WindowsApps` (older UWP) are not here;
  `Content` folders of moved or leftover installs can mislead
  ([DLSS Swapper #375](https://github.com/beeradmoore/dlss-swapper/issues/375)).

## 4. Listing source B: installed packages (Windows API / registry)

- **Windows API** (VERIFIED, [Microsoft docs](https://learn.microsoft.com/en-us/uwp/api/windows.management.deployment.packagemanager.findpackagesforuser),
  updated 2026-10-21): `PackageManager.FindPackagesForUser("")` returns
  packages **for the current user, no admin needed**; each `Package`
  has name, publisher, version, install location. Needs the
  `packageQuery` capability for packaged callers; a normal desktop
  process is fine (GUESS: confirm). The package properties tell
  frameworks, resource packs and games apart (REPORTED filter:
  exclude framework and resource packages, DLC without an application,
  the Xbox and Store apps themselves).
- **Registry** (REPORTED, irori PR #70 and tako-launcher PR #40; irori's own PR says
  the Gaming Services key layout was not verified on a real machine):
  `HKLM\SOFTWARE\Microsoft\GamingServices\PackageRepository\Package`
  lists the packages known to Gaming Services; per-user package state
  is under the AppModel repository in HKCU. Not documented by Microsoft;
  it can change. Prefer the API, use the registry as a cross-check.
- **A package is "a game" if** it has `MicrosoftGame.config`, lives in a
  gaming root, or Gaming Services lists it (irori rule; REPORTED).
  `xboxservices.config` marks UWP titles with Xbox Live (REPORTED,
  tako-launcher).
- Playnite's Xbox plugin uses `Programs.GetUWPApps()` (inside Playnite
  core, not in the extension repo) and matches each package to the
  owned-title list from Microsoft web calls (VERIFIED in
  [XboxLibrary.cs](https://github.com/JosefNemec/PlayniteExtensions/blob/master/source/Libraries/XboxLibrary/XboxLibrary.cs)).

Mapping to the contract (`docs/spec/providers.md`): `external_id` = PFN;
`title` from `MicrosoftGame.config` (fallback: folder or package name);
`install` = `installed` when the package is registered for the user and
`Content` exists; `unavailable` when the drive is missing; `<base>` =
`Content` folder. A package registered by **another Windows user** is not
launchable for this user (GUESS).

**Host gap:** the current `HostApi` has `read_registry` for one value,
`stat`, `list_dir`, `read_file`. Source B needs "enumerate installed
packages for the current user", a new host call (read-only, and
`FindPackagesForUser` is not a file or registry read). The `.GamingRoot`
and `Content` reading fits the existing calls, except that
`WindowsApps` is access-controlled (GUESS) and the host also refuses
reparse points everywhere, which `XboxGames` junctions might hit (test).

## 5. Launching

- **How** (REPORTED, several projects; the Microsoft API is VERIFIED):
  `explorer.exe shell:AppsFolder\<PFN>!<AppId>` or
  `rundll32 shell32.dll,ShellExec_RunDLL shell:AppsFolder\<PFN>!<AppId>`;
  or call `IApplicationActivationManager::ActivateApplication(aumid,
  args, options, &pid)`, which **returns the process id of the app
  instance** (VERIFIED, [Microsoft docs](https://learn.microsoft.com/en-us/windows/win32/api/shobjidl_core/nf-shobjidl_core-iapplicationactivationmanager-activateapplication),
  updated 2024-02-22; "Windows Store app", GDK games are included in
  practice, GUESS).
  The second form is better for us: a real pid and `AO_NOERRORUI` to
  avoid system dialogs. Playnite and irori both go through the shell
  (REPORTED).
- **Never start the game's own `.exe` from the `Content` folder.**
  Reported launchers deliberately skip `gamelaunchhelper.exe` and use the
  AUMID, because the package identity and Gaming Services licensing are
  applied by the activation (REPORTED; the claim that a direct start
  fails is a GUESS, not tested).
- **Maps to** the planned `ActivateApp` step in `LaunchStep` (spec says
  "planned, not built"): `{ aumid }`, plus optional arguments.
- **Process tracking:** the activated process is **not our child**, so
  the Job Object method used for `Spawn` does not apply. Options:
  (a) use the pid that `ActivateApplication` returns as the root and walk
  the tree (GUESS: the first pid may be a launcher stub that spawns the
  real game), (b) `TrackingHint::InstallDir` on the `Content` folder
  (irori's "GameWatch" does this; REPORTED), (c) packaged-process APIs
  that map a process to its package full name (GUESS: exists, not
  researched). Option (b) is already in our contract.
- **Preconditions:** the user is signed in to the Xbox app / Microsoft Store
  with an account that owns the game (or has Game Pass) and Gaming
  Services is installed and running. A third-party launcher
  that "uses the Xbox app account but a different Store account" can
  fail with sign-in errors (REPORTED, a blog summarized by a search).
  The launch plan's `expect.client_may_prompt` should be true.
- **Mods and file tampering:** the `Content` folder of GDK titles is
  readable and, since the Xbox app moved to normal folders, writable by
  the user (REPORTED; unverified); but modifying game files can break
  updates and license checks. Our "game stays clean" principle suggests
  not planning layered mods for these packages until tested.
- **Offline:** most Game Pass titles need a license check from time to
  time; "offline mode" for Microsoft Store apps depends on the account's
  home PC setting (GUESS from general Store behavior; not researched).
- **Game Pass subscription ends:** the games stay installed but fail to
  launch (GUESS from general behavior). The plugin cannot tell
  beforehand; show the launch failure.

## 6. Anti-cheat and compatibility

- Many GDK games run on the Microsoft Store runtime with their own
  anti-cheat (EAC, BattlEye). We only start the game the official way.
  Do not add overlays or injection; this is the same rule as for other
  stores. Our "clean launch" idea (disabling third-party Vulkan layers
  through env vars) applies to the activated process only if the
  environment of the calling process is inherited (GUESS: package
  activation may not pass the caller's environment; test).

## 7. Saves

- **Where** (VERIFIED, [Microsoft GDK docs](https://learn.microsoft.com/en-us/gaming/gdk/docs/features/common/game-save/game-saves-walkthroughs-and-samples?view=gdk-2604),
  archived page, updated 2026-12-02; the current docs moved to
  docs.xbox.com): local game saves on PC are at
  `%LOCALAPPDATA%\Packages\<PACKAGE_NAME>\SystemAppData\xgs\<HexXuid>_<Scid>\`
  (the `XGameSaveFiles` API: **plain files and folders**) or
  `...\SystemAppData\wgs\<HexXuid>_<Scid>\` (the `XGameSave` API: **opaque
  containers** with a `containers.index` file and GUID-named blobs;
  REPORTED by consumer guides, Microsoft's page only gives the path).
  `<PACKAGE_NAME>` is the PFN. The Microsoft page is the only
  primary source; the blobs' internal format is **not documented there**.
- **No-code cloud saves:** titles can declare `NoCodePCRoot` in
  `MicrosoftGame.config` (relative to `SavedGames`, `AppData`,
  `LocalAppData`, `LocalAppDataLow`, `ProgramData`, `Public` or
  `UserProfile`). The system redirects the game's normal file writes
  into `XGameSaveFiles` storage **only when the game is started as a
  package** (VERIFIED, same page): a direct exe launch reads the real
  folder, which may be empty, so saves "disappear". Another reason never
  to start the exe directly.
- **Other games** write ordinary files (e.g. Unreal titles under
  `%LOCALAPPDATA%\<Game>\Saved\SaveGames`), found through the ludusavi
  manifest like any other game (REPORTED; I found no wgs rules in the ludusavi manifest, but my
  GitHub code search returned nothing at all and may not index the big
  manifest file, so treat this as unknown).
- **Our snapshot engine fits for `xgs` and ordinary files.** For `wgs`
  containers, snapshotting the **whole `wgs\<HexXuid>_<Scid>` folder**
  is possible (it is just files; consumer guides say copy the whole
  folder, never single blobs). **Restoring** is risky: Gaming Services
  tracks the containers, sync state and a lock; Microsoft's page says
  modifying data "when the title doesn't have a lock causes conflicts"
  (VERIFIED). So: snapshot yes; restore only with the game closed,
  Gaming Services idle (GUESS: how to know), and a warning. Add to the
  rollback rules (D27 style) before enabling.
- `<storeUserId>` for these paths is the hex Xbox user id (`HexXuid`)
  plus SCID; the provider can list the folders under `SystemAppData` and
  expose them as `save_roots` values. Not designed in detail.

## 8. Cloud and conflicts

- Gaming Services syncs both APIs with Xbox cloud storage; upload happens
  when the title exits, the user signs out, the power state changes or
  30 minutes pass without writes (no-code saves; VERIFIED, same page).
  "Wait 10 to 30 seconds after closing the game for the OS to upload and
  release the lock" (VERIFIED).
- **OneDrive can also sync some of these locations** and conflict with
  the cloud sync (VERIFIED, same page, about `AppData`). Our snapshots
  would not conflict, but our restore could trigger a "sync conflict"
  dialog next launch (the page lists lock conflicts, cloud sync
  conflicts, offline failures, corrupted saves as system dialogs;
  REPORTED via search summary of the Xbox docs).
- Practical rule for Asobia: after a rollback of Xbox saves, warn that
  the cloud may offer or push its own copy; never change cloud settings
  ourselves (principle 4: do not tamper with the client's data).

## 9. Legal and terms-of-service risk

- **Lowest risk of the four stores**: all actions are official Windows
  APIs used the intended way (list packages, activate an app), no private
  endpoint, no impersonation, no account token.
- We must still avoid: writing into `WindowsApps` or the package's
  `Content` folder, touching Gaming Services' state, editing
  registry keys, and anything that makes a game run without a license.
  Principle 4 covers it.
- Microsoft's Store terms about third-party launchers were not read.

## 10. Licenses and what Asobia may ship

No third-party program is needed. Reference code: Playnite's Xbox plugin
(MIT), irori and tako-launcher PRs (licenses not checked, treat as
ideas). GameFinder (NuGet) also has an Xbox handler (license not
checked). Our own Rust code would call Windows APIs through `windows` or
`windows-sys` (in `asobia-platform`; both MIT OR Apache-2.0, to confirm
with `cargo deny` when added).

## 11. What the plugin would need from the host

See `store-plugins-summary.md`. For Xbox: read `.GamingRoot` and `Content`
files (`read_file`, `list_dir`), a new "list installed app packages for
the current user" host call, a new "activate app by AUMID, return pid"
host action (this is **not a read**, so it must go through the launch
pipeline and not through `HostApi`), optionally an `ms-windows-store:`
URI opener. No network, no secrets.

## 12. Not checked

- Nothing was run on a real Game Pass install. Every claim about
  `.GamingRoot` layout, registry keys, `gamelaunchhelper.exe`, folder
  permissions and the AUMID launch comes from other projects' PRs,
  of which at least one says itself that it was not verified on a real
  machine.
- Not researched: how Game Pass license expiry looks to a launcher,
  whether activation passes environment variables, the exact `wgs`
  blob format, how Xbox Play Anywhere games differ, ARM64 devices, and
  Microsoft's terms for third-party launchers.
