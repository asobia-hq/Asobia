# Retention, pins and garbage collection

The vault only grows when snapshots are taken. Three features make it
shrink, and each one is built so that a bug costs disk space, not saves:

- **Retention** decides which snapshots of a game are no longer needed and
  moves their manifests into the quarantine.
- **Pins** mark snapshots that retention must never touch.
- **Garbage collection (GC)** moves objects that no manifest uses into the
  quarantine, and empties quarantine batches that are due.

The quarantine (`trash/`) is the safety net: nothing leaves the vault
directly. A file is deleted only after it sat in the quarantine for at
least 7 days (see "When a batch is due"). Within that time a human (or a
later feature) can move it back.

Code: `crates/asobia-saves/src/retention.rs`, `gc.rs`, `vault/pins.rs`,
`vault/trash.rs`. Layout on disk: `docs/spec/vault-format.md`. Invariants
7 and 8: `docs/spec/saves-invariants.md`.

## Retention

### The policy

Defaults (decision D17 in the plan, plus floors for `pre_restore`):

| Rule | Default | Field of `RetentionPolicy` |
|---|---|---|
| the newest automatic snapshots of a game | 10 | `keep_last` |
| plus the best snapshot of each day | for 14 days | `daily_days` |
| plus the best snapshot of each week | for 8 weeks | `weekly_weeks` |
| `pre_restore` snapshots | at least 30 days | `pre_restore_days` |
| plus the newest `pre_restore` snapshots, whatever their age | 3, never fewer than 1 | `keep_pre_restore` |
| pinned snapshots | forever | (pins) |
| snapshots an unfinished restore names | until the restore is settled | (journals) |
| snapshots an abandoned restore names | until its journal is forgotten | (journals) |
| snapshots dated in the future | until their time has passed | (always) |
| the only snapshot of a game | forever | (always) |

A snapshot is kept if **any** of these reasons applies. They are checked in
this order, and the first one is reported (`KeepReason`):

0. `UnfinishedRestore`: a restore journal names it as its target or its
   `pre_restore` snapshot. This counts a pending journal
   (`restores/<game key>/<op id>.json`, see `restore.md`) and an
   abandoned one (`<op id>.abandoned.json`) alike. Recovery deletes a
   user's moved-away file only while the vault holds its content, and the
   `pre_restore` snapshot is the way back, so neither may go while the
   restore is unfinished, whatever the policy. An abandoned restore was
   never finished either: its leftovers may still need the `pre_restore`
   snapshot. Its journal holds the two snapshots until the user removes
   it with `Vault::forget_abandoned_restore`. `Vault::plan_retention`
   sets this reason from the journals before asking the rules below; the
   pure `decide` does not know about journals.
1. `Pinned`: it has a pin.
2. `Manual`: its kind is `manual`. The user took it on purpose, so only the
   user removes it. (The plan counts only "automatic" snapshots; this makes
   the gap explicit.)
3. `UnknownKind`: a kind from a newer Asobia. We do not know what it means,
   so we keep it.
4. `FutureDated`: it is dated after `now`. Some clock was wrong (this one
   now, or the one that took it), so its age cannot be judged. Every such
   snapshot is kept, not only the best one of its future day.
5. `RecentPreRestore`: kind `pre_restore`, taken less than
   `pre_restore_days` days before now. After that it is an ordinary
   automatic snapshot.
6. `Newest`: the newest snapshot of the game, of any kind. This is what
   makes "the only snapshot is never dropped" true even with a policy of
   zeros.
7. `NewestComplete`: the newest snapshot with `complete: true`. Without
   this rule, a game whose save file is always busy could end up with only
   incomplete snapshots once the complete ones age out.
8. `LastPreRestore`: one of the `keep_pre_restore` newest `pre_restore`
   snapshots, and always the newest one, even with `keep_pre_restore`
   set to 0. A floor under rule 5: with the clock set far ahead, every
   `pre_restore` looks old, and the way back from the last restores would
   be lost. The floor of 1 is like rules 6 and 7: "undo the last restore"
   cannot be switched off by policy.
9. `LastN`: one of the `keep_last` newest automatic snapshots.
10. `Daily`: the best automatic snapshot of its UTC day, for days less than
    `daily_days` days back (today is day 0).
11. `Weekly`: the best automatic snapshot of its week (Monday to Sunday,
    UTC), for weeks less than `weekly_weeks` weeks back (this week is
    week 0).

Everything else is dropped.

Terms:

- **Automatic** means any kind except `manual` and unknown kinds, so
  `pre_launch`, `post_exit`, `pre_restore`, `external_change` and
  `baseline`.
- **Newest** means the latest `created_at`. Two snapshots with the same
  time are ordered by their manifest file name, which is what the vault
  lists them by.
- **The best snapshot of a day (week)** is the newest complete one of that
  day (week), or the newest one if none is complete.
- **Days and weeks are calendar buckets in UTC**, not "24 hours before
  now". A calendar bucket never changes once the day is over, so the
  snapshot chosen for a day stays chosen. With sliding windows the choice
  would move every hour and drop more than intended. UTC, because the
  vault is shared between devices in different time zones and the logic
  must not depend on the clock settings of the PC.
- **Now** is passed in as a value. The logic never reads the clock, so
  tests are exact.

The decision is a pure function, `retention::decide`, from the facts of
one game's snapshots (time, kind, complete, pinned) to a verdict for each.
Property tests check every rule above on random inputs (invariant 8), plus
one property that makes retention safe to repeat: running `decide` again on
the snapshots it kept keeps all of them. So a retention run that was
interrupted and run again never drops more than one full run would, and
the order of the moves does not matter.

### Applying it

`Vault::plan_retention` reads every manifest and every pin and returns the
plan without touching anything. `Vault::apply_retention` makes the same
plan and moves each dropped manifest into one quarantine batch. It never
deletes a manifest.

A game is skipped as a whole (nothing of it is dropped, and the plan says
why) when any of its manifests, its pins or its restore journals (pending
or abandoned) cannot be read (a journal could name any snapshot). An
abandoned journal that cannot be read keeps its game skipped until it is
forgotten: that is the price of not guessing. A manifest we
cannot read might be the only good snapshot or a pinned one; guessing is
not allowed. A copy left by a sync tool (`...sync-conflict-....json`) is
such a manifest, so a game with one is skipped until it is cleaned up.

`apply_retention` takes `&mut Vault`, for the same reason as GC (below).

## Pins

Manifests never change, so a pin cannot be a field in the manifest. A pin
is its own small file next to the snapshots:
`pins/<game key>/<manifest file name>`, holding `{"pinned_at": "<time>"}`.

- `Vault::pin` refuses a snapshot that is not in the vault, and is a no-op
  for a snapshot that is already pinned (the first `pinned_at` stays).
- `Vault::unpin` deletes the pin file. It is the one place outside the
  quarantine where the vault deletes a published file, and it is a label,
  not saves: losing a pin loses no data.
- A pin whose manifest is in the quarantine wins: GC moves the manifest
  back (step 1 below), and emptying never deletes a manifest that has a
  pin. This happens when the pin arrives after retention moved the
  manifest (from another device, or written by hand).
- A pin whose manifest is nowhere means nothing.
- One file per pin, not one list per game: two devices that pin different
  snapshots never write the same file, so a sync tool never makes a
  conflict copy of it.

## Garbage collection

`Vault::collect_garbage(now, this_device)` runs these steps. `this_device`
is the id the device's snapshots carry.

1. **Pinned manifests come back.** Every manifest in the quarantine that
   has a pin is moved back to `snapshots/` (unless one of that name is
   already there).
2. **Mark.** Read every `*.json` in every folder of `snapshots/` and
   collect the objects they use. Every folder counts, not only valid game
   keys: a folder a sync tool or a person renamed (`steam-1 (1)`) is
   ignored by readers, but its objects must not be swept. Unlike
   `read_manifest`, GC does not insist that the file name matches the
   content: a sync tool's copy of a manifest still protects the objects it
   names. GC stops before deleting anything, with `SavesError::BadManifest`
   naming the file relative to the vault, when:
   - a `*.json` cannot be parsed as a manifest. One stray file that is not
     a manifest (say, `settings.json` copied there by hand) blocks GC until
     it is moved out of `snapshots/`. That is on purpose: GC cannot tell a
     stray file from a damaged manifest, and the error says which file it
     is and what to do;
   - a manifest has a format other than 1 (a newer format may refer to
     objects in ways this code cannot see);
   - an entry directly in `snapshots/` is a link. Links are never
     followed, and what is behind one might be manifests.
3. **Rescue.** Every used object that is missing from `objects/` but sits
   in the quarantine (as a real file in real folders) is moved back.
4. **Sweep.** Every file in `objects/` that has an object name and is not
   used is moved into a new quarantine batch. Files with other names are
   left alone: the vault does not delete what it did not create.
5. **Again.** Steps 1 to 3 run once more. Within one process nothing can
   add a manifest during GC (see below), but a sync tool can drop one into
   the folder at any time. Missing that would cost a save; checking again
   costs one more read of the manifests.
6. **Count devices.** If the vault shows more than one device, GC stops
   here and reports `TrashEmptying::HeldForSeveralDevices`. See "Several
   devices".
7. **Empty the quarantine.** Batches that are due are emptied (see below).

### When a batch is due

A batch is due only when both of these are at least 7 days before `now`:

- the time in the batch name, written by the clock of the device that made
  it;
- the "first seen" time in `trash/<batch>/seen-<device>.json`, a marker
  this device writes the first time GC lists the batch. It is never written
  by the run (or the session of the `Vault` value) that made the batch, so
  it carries a later clock reading.

Why both: a batch made while the clock was behind (or synced in from a
device whose clock was) has a name that looks old at once. One wrong clock
reading must not expire a batch. A marker written by another device does
not count, because its clock is not ours. File times are not used at all:
a rename keeps them.

What this does not cover: a clock that stays wrong over two GC runs and
then jumps forward. The quarantine is a safety net against mistakes in GC,
not a defence against a clock that lies for days.

### What emptying deletes

Only files the vault itself would have written, by their names, found by
walking real folders (never a link, at any level from `trash/` down):

- **objects** (`objects/<2 hex>/<62 hex>`). One that no manifest uses is
  deleted. One that a manifest uses is deleted only if the copy in
  `objects/` is checked intact against its hash. If that copy is damaged
  and the quarantine copy is intact, the quarantine copy replaces it in one
  rename (the same healing `put_object` does). Otherwise it stays.
- **manifests** (`snapshots/<game key>/<time>-<device>-<id>.json`, the
  exact pattern `SnapshotManifest::file_name` makes), unless they have a
  pin. Other files in those folders, even ones ending in `.json`, stay.
- **markers** (`seen-<uuid>.json`), and only once the batch holds no
  `objects` or `snapshots` folder any more, so a batch that keeps
  something also keeps its "first seen" date.

Then the folders that are left empty go. Anything else stays, and so does
its folder.

### Several devices

Sync between devices has no design yet. Until it has one, GC empties the
quarantine only in a vault that one device uses. The devices it counts are
this device, every device id in a manifest in `snapshots/` or in the
quarantine (a quarantined manifest that cannot be read counts as one more),
and every `devices/*.json`. With more than one, nothing is deleted, the
report says `HeldForSeveralDevices { devices }`, and only disk space is
lost. Retention and the sweep still run: they only move files into the
quarantine.

The reason: a device that was offline for more than 7 days can come back
with a manifest that uses an object another device already deleted from
the quarantine. With nothing deleted, the next GC rescues it.

What holds, and for whom:

- **One device** (one Asobia using the vault, no sync tool): an object a
  manifest uses is never deleted, a manifest with a pin is never deleted,
  and nothing is deleted without at least 7 days in the quarantine as
  this device's clock sees it.
- **Several devices**: nothing is deleted at all. Everything above still
  holds trivially.
- **Deferred to the sync design**: emptying the quarantine of a shared
  vault; a sync tool that delivers a manifest before its objects; a sync
  tool that deletes files on its own. The vault lock protects one
  computer only.

### No snapshot can be written during GC

`collect_garbage` and `apply_retention` take `&mut Vault`. A snapshot is
written through a `SnapshotWriter`, which holds `&Vault` from
`begin_snapshot` until `finish`. The borrow checker therefore refuses any
program that runs GC while a snapshot is being written with the same
vault, and there is no other way to write a manifest. A second `Vault`
value on the same folder cannot exist either: opening takes an exclusive
lock (`locks/vault.lock`), in this process or any other.

A doc test that must not compile (`gc.rs`) keeps this true.

What the lock does not cover: a sync tool (Syncthing, OneDrive) writing
into the vault folder from another device. Step 5 and the quarantine cover
that case: an object swept just before such a manifest arrives is rescued
by the same run or by the next run.

### A quarantined object that is needed again

Two ways it can happen, and what keeps the content:

- **A new snapshot stores the same content.** `put_object` sees no object
  in `objects/` and writes a fresh copy. The quarantine copy is deleted
  when its batch is emptied, but only after the fresh copy is checked
  intact. Nothing reads from the quarantine for a snapshot, so a snapshot
  never depends on it.
- **A manifest that uses it comes back** (put back by hand from the
  quarantine, a pin that arrives, or a sync tool). The next GC rescues the
  object in step 3, and the quarantine is never emptied of an object a
  manifest still uses unless `objects/` holds an intact copy.

Until that next GC, `verify` reports the object as missing. That is
honest: it is not in `objects/`.

## Crashes

GC and retention only rename files into and out of the quarantine, write
"first seen" markers, and delete files from due batches. A crash between
two such steps leaves a vault where every manifest still has its objects
(in `objects/` or, for a rescue that did not finish, in the quarantine).
The next GC finishes the work. The crash tests in `crash_tests.rs` stop
both features after every single file system operation, run them again
with the real file system, and check that they end where one
uninterrupted run ends.
