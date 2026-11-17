# Retention, pins and garbage collection

The vault only grows when snapshots are taken. Three features make it
shrink, and each one is built so that a bug costs disk space, not saves:

- **Retention** decides which snapshots of a game are no longer needed and
  moves their manifests into the quarantine.
- **Pins** mark snapshots that retention must never touch.
- **Garbage collection (GC)** moves objects that no manifest uses into the
  quarantine, and empties quarantine entries older than 7 days.

The quarantine (`trash/`) is the safety net: nothing leaves the vault
directly. A file is deleted only after it sat in the quarantine for 7 days.
Within that time a human (or a later feature) can move it back.

Code: `crates/asobia-saves/src/retention.rs`, `gc.rs`, `vault/pins.rs`,
`vault/trash.rs`. Layout on disk: `docs/spec/vault-format.md`. Invariants
7 and 8: `docs/spec/saves-invariants.md`.

## Retention

### The policy

Defaults (decision D17 in the plan):

| Rule | Default | Field of `RetentionPolicy` |
|---|---|---|
| the newest automatic snapshots of a game | 10 | `keep_last` |
| plus the best snapshot of each day | for 14 days | `daily_days` |
| plus the best snapshot of each week | for 8 weeks | `weekly_weeks` |
| `pre_restore` snapshots | at least 30 days | `pre_restore_days` |
| pinned snapshots | forever | (pins) |
| the only snapshot of a game | forever | (always) |

A snapshot is kept if **any** of these reasons applies. They are checked in
this order, and the first one is reported (`KeepReason`):

1. `Pinned`: it has a pin.
2. `Manual`: its kind is `manual`. The user took it on purpose, so only the
   user removes it. (The plan counts only "automatic" snapshots; this makes
   the gap explicit.)
3. `UnknownKind`: a kind from a newer Asobia. We do not know what it means,
   so we keep it.
4. `RecentPreRestore`: kind `pre_restore`, taken less than
   `pre_restore_days` days before now. After that it is an ordinary
   automatic snapshot.
5. `Newest`: the newest snapshot of the game, of any kind. This is what
   makes "the only snapshot is never dropped" true even with a policy of
   zeros.
6. `NewestComplete`: the newest snapshot with `complete: true`. Without
   this rule, a game whose save file is always busy could end up with only
   incomplete snapshots once the complete ones age out.
7. `LastN`: one of the `keep_last` newest automatic snapshots.
8. `Daily`: the best automatic snapshot of its UTC day, for days less than
   `daily_days` days back (today is day 0).
9. `Weekly`: the best automatic snapshot of its week (Monday to Sunday,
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
- Snapshots dated in the future (a wrong clock) count as "recent" for every
  rule, so they are kept until their time has passed.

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
why) when any of its manifests or its pins cannot be read. A manifest we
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
- A pin whose manifest is gone is ignored.
- One file per pin, not one list per game: two devices that pin different
  snapshots never write the same file, so a sync tool never makes a
  conflict copy of it.

## Garbage collection

`Vault::collect_garbage(now)` runs these steps:

1. **Mark.** Read every manifest in `snapshots/` and collect the objects
   they use. If any manifest cannot be read or parsed, GC stops before
   moving anything (`SavesError::BadManifest` or an I/O error). Unlike
   `read_manifest`, GC does not insist that the file name matches the
   content: a sync tool's copy of a manifest still protects the objects it
   names. A manifest of a format other than 1 also stops GC, because a
   newer format may refer to objects in ways this code cannot see.
2. **Rescue.** Every used object that is missing from `objects/` but sits
   in the quarantine is moved back. This is how a manifest that was put
   back by hand gets its objects back.
3. **Sweep.** Every file in `objects/` that has an object name and is not
   used is moved into a new quarantine batch. Files with other names are
   left alone: the vault does not delete what it did not create.
4. **Mark again and rescue again.** Manifests are read once more and their
   objects rescued. Within one process nothing can add a manifest during
   GC (see below), but a sync tool can drop one into the folder at any
   time. Missing that would cost a save; checking again costs one more
   read of the manifests.
5. **Empty the quarantine.** Batches whose time is at least 7 days before
   `now` are emptied: their objects and manifests are deleted, then their
   empty folders. An object that a manifest still uses and that is not in
   `objects/` is never deleted (rescue should have moved it; this check is
   a second line of defence). Files that GC did not put there (any other
   name) are left alone, and so is their folder.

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
into the vault folder from another device. Step 4 and the 7-day quarantine
cover that case: an object swept just before such a manifest arrives is
rescued by the same run or by the next run within 7 days.

### A quarantined object that is needed again

Two ways it can happen, and what keeps the content:

- **A new snapshot stores the same content.** `put_object` sees no object
  in `objects/` and writes a fresh copy. The quarantine copy is deleted
  when its batch expires; the fresh copy is used. Nothing reads from the
  quarantine for a snapshot, so a snapshot never depends on it.
- **A manifest that uses it comes back** (put back by hand from the
  quarantine, or arriving from a sync tool). The next GC rescues the
  object in step 2, and the quarantine is never emptied of an object a
  manifest still uses (step 5).

Until that next GC, `verify` reports the object as missing. That is
honest: it is not in `objects/`.

## Crashes

GC and retention only rename files into and out of the quarantine, and
delete files from expired batches. A crash between two such steps leaves
a vault where every manifest still has its objects (in `objects/` or, for
a rescue that did not finish, in the quarantine). The next GC finishes the
work. The crash tests in `crash_tests.rs` stop both features after every
single file system operation and check this.
