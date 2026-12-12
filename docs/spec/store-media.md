# Pictures by address: owners, the media plan and the cache

The daemon downloads the pictures stores publish at an address and gives the
window only local files. This spec says which picture of each kind a game
shows, who may ask which host, in what order pictures are downloaded, and
what the cache keeps when it is full. The code is `asobia-daemon`'s
`media_plan.rs` (the table) and `store_media.rs` (the queue and the cache).
What a provider may say about its pictures is in `providers.md` ("Remote
assets"); the plugin's hosts are in `plugins.md` ("Media hosts").

## The media plan

One table holds, for each kind of picture, the sources in order (the first
that has a picture now wins) and how the kind is downloaded.

| Kind | Sources, in order | Downloaded | Rank | Pin | Past half the cache |
|---|---|---|---|---|---|
| `cover` | copy's file, copy's download, daemon owner's download | yes | 0 | always | still downloaded |
| `icon` | copy's file, copy's download, daemon owner's download | yes | 1 | always | still downloaded |
| `logo` | copy's file, copy's download, Epic store page, daemon owner's download | yes | 2 | while it fits | not downloaded |
| `hero` | copy's file, copy's download, daemon owner's download | yes | 3 | while it fits | not downloaded |
| `header` | copy's file | no | - | - | - |

- **Copy's file**: a picture a store client keeps on disk for one of the
  game's copies (`local_assets`: Steam's `librarycache`, a program's own
  icon). Only a plain local file now, the default language before a
  localized one, the normal size before the double one. The copies are
  looked at in the order the card shows them (installed ones first).
- **Copy's download**: a picture one of the game's copies names at an
  address (`remote_assets`), once it is in the cache of the copy's provider.
- **Epic store page**: the logo of the Epic store page of the game's Epic
  copy, only for a game with no Steam copy, and only when the page is in the
  cache (never waited for).
- **Daemon owner's download**: a picture a daemon owner holds for the game
  (next section), once it is in that owner's cache.

A source never asks the network while the window waits: every source
answers from what is on disk now. A game's own store comes before anything
the daemon found elsewhere.

## Owners and their hosts

Every picture to download is a want of **(owner, URL, kind, game)**. Only
the owner's hosts are ever asked, and each owner has its own folder,
`cache/store-media/<owner>/`, and its own pass.

| Owner | Who says the URL | Hosts |
|---|---|---|
| a provider (`epic`) | the provider, in its copies' `remote_assets` (a proposal) | the plugin manifest's `media_hosts`, nothing else |
| `steam-store` (daemon owner) | the daemon itself, from the names Steam's appinfo gives (`steam_art.rs`, next section) | `shared.akamai.steamstatic.com`, `cdn.cloudflare.steamstatic.com` |

Valve serves the same store art from more hosts
(`shared.cloudflare.steamstatic.com`, `shared.fastly.steamstatic.com`,
`cdn.akamai.steamstatic.com` and others). The daemon builds `steam-store`'s
URLs itself on the two hosts above; a URL copied from a store answer on any
other host is dropped. Widening the list is a change of this spec.

- A provider's wants are read again from its **installed** copies at every
  pass (at most 8 per copy), so they need no list of their own.
- A daemon owner's hosts are fixed in the daemon (`DAEMON_OWNERS`). A
  plugin whose id is a daemon owner's name gets no hosts: no manifest can
  name hosts for a daemon owner or widen them. Its scan starts no pass, and
  its copies never show the daemon owner's pictures.
- A daemon owner's wants are held in memory, by game: naming a game again
  replaces what it had (also when every want naming it is dropped), the
  others stay; the daemon can also let go of a game's wants. A want is
  dropped when its game is not a game key of the library, its URL is too
  long, or it repeats one of its game's. At most 8 wants of a game and 4096
  games per owner; past that the game named longest ago (by the last time
  it was named) goes. They do not outlive the daemon: whoever finds them (a
  scan) queues them again.
- Every pass of a daemon owner looks at all its wants in the cache, so a
  producer queues what one scan found in one call, not game by game. A call
  that changes nothing starts no pass.
- When a daemon owner's wants change, the window's view is built again
  after the next pass even if it downloads nothing (the new URL may already
  be in the cache, a game may be gone). A pass also builds it while it
  runs, for what it kept so far: after its first new picture, then at most
  once every 2 s (`PASS_PROGRESS_EVERY`), so a long pass (a first Steam
  scan: hundreds of pictures) shows its covers as they come, not all at its
  end. A pass running when they change ends
  at its next picture, and one more pass runs with the new wants.
- An owner with no hosts gets no request and no folder. An owner's name
  must be a plain folder name (lower case letters, digits, `-`, `_`, at
  most 32).
- A URL must be `https:` on one of the owner's hosts, at most 2048
  characters, with no port, user part or address (`asobia_net::HttpsUrl`).
  Anything else is dropped without a request.

## Steam's art for the gaps (`steam-store`)

Steam's appinfo names, for most apps, the files of the library's pictures
on Steam's servers and where the logo sits (`providers.md`, "Store art").
After every Steam scan the daemon (`steam_art.rs`):

- takes a name only in a shape Steam writes: `<stem>.jpg` or `<stem>.png`
  (letters, digits, `_`, `-`, at most 64), alone or under a folder of 40
  lower case hex digits; an icon is 40 lower case hex digits; the app id is
  digits only. Anything else is dropped and builds no address;
- builds the addresses itself, never from a provider's text:

  | Kind | Address |
  |---|---|
  | cover, hero, logo | `https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/<app>/<file>` |
  | icon | `https://cdn.cloudflare.steamstatic.com/steamcommunity/public/images/apps/<app>/<hash>.jpg` (the community icon, 32 px) |

- queues only the **gaps**: a kind the copy's `librarycache` already has a
  picture of (any language, any size) is not asked (the media plan shows
  the local file first anyway). Every playable Steam copy the scan saw
  counts, installed or not (a card shows its cover either way). What the
  scan says replaces what was held, in one call (`StoreMedia::replace`),
  game by game:

  | The scan saw the game | What was held for it, and its logo's place |
  |---|---|
  | with art from appinfo (even if no name of it was taken) | what this scan says: its gaps, or nothing when it has none |
  | without any art (appinfo not read, a broken record, an app appinfo does not know) | kept: an unreadable appinfo is not "no pictures" |
  | not at all, after a whole scan | gone: the game has no playable Steam copy now |
  | not at all, after an incomplete scan (a library or manifest not read) | kept, as its copy is |

- asks nothing for the program's icon (`clienticon`, an ICO): the cache
  keeps only JPEG and PNG. The community icon (JPEG) stands in for it;
- keeps where each Steam game's logo sits, for `game.get`'s
  `logo_position` (`ipc.md`, protocol 1.14), in memory, by the same table.

Steam's made-up portrait (its wide picture over a blur, for many older
games) is not a gap filled here: appinfo then names no cover, or one that
Steam's servers may serve made up as well, and nothing in appinfo tells
the two apart.
Wherever the file comes from, the window tells it by comparing it with the
game's header and draws a card instead (`client/src/card_art/portrait.rs`).
GetItems (the store's keyless lookup by id) is not used yet: an app
appinfo knows no art of gets none from here.

## A pass

- **Order.** The kinds the media plan downloads, by rank: covers, icons,
  logos, heroes. Within a kind, as listed. One URL named as two kinds is the
  kind of the lower rank (a cover before a hero).
- **Fair.** At most 3 downloads at once for the whole library, across all
  owners. One pass at a time per owner: a pass asked for while one runs runs
  once more after it, not a second time at once.
- **Budgets.** One pass of one owner takes at most 400 requests and
  128 MiB of new files. Both are counted right before a request goes out
  (after the cache, the wait of a failure, the wait for a place and the
  preparing of the file: a fault of this computer before that costs no
  request), the bytes reserved at the largest a picture may be (8 MiB) and
  settled to the file's real size. A picture that does not fit only because
  other requests are still out goes back in the line, without a place held,
  until they give their reservations back; the pass is over when what has
  already come leaves no room. The check and the reservation are one step,
  so the limits hold with three downloads at once.
- **Budget spent.** A pass that spent its requests or bytes with pictures
  left is remembered like an interrupted one and goes on at the next poll of
  the library watch (every 5 seconds), not at the next scan or queue.
- **The switch.** The setting "pictures and trailers from stores"
  (`trailers.download`) is the one switch of every owner. Off, no request
  goes out (the stored value is read before the first scan), and the
  pictures already kept still show. Turned off while a pass runs, the pass
  ends at its next picture.
- **No download while a game runs.** A worker asks before each picture, as
  about the switch; a game started ends a running pass at its next picture.
- **Interrupted.** A pass stopped by the switch or by a game is remembered
  per owner and goes on at the first poll of the library watch after
  pictures may be asked for again, not at the next scan. A daemon owner's
  wants are still held then; a provider's are read again.

## The cache

- `cache/store-media/<owner>/`, one file per URL (named by the URL's hash),
  only JPEG or PNG by their bytes and their end (a WebP is refused: the
  window's Qt has no WebP plugin), at most 8 MiB a file and 4096 pixels a
  side or 16 million in all by the picture's own header, no links in the
  folder. Past 256 MiB the oldest files that are not pinned go.
- **Pins.** Covers and icons are pinned: the trim never takes them (the
  library's list shows them). Logos, then heroes, are pinned only while they
  fit beside them (the pinned pictures still to come counted at the largest
  size, except one that waits out a failure: it is not asked in that pass);
  the others can be evicted, so a new game's cover finds room as long as the
  covers and icons themselves fit the cache.
  The picture about to be asked for is pinned before the request.
- **Half the cache.** Past half the cache no logo or hero is downloaded;
  past all of it nothing is (pictures already in flight may pass it by at
  most two).
- The trim runs whenever the pinned set changes, also when there is nothing
  to fetch; a pass that took a file away tells the windows, so none keeps
  its path.
- **Failures** wait ten minutes, then an hour, then a day, until the URL
  changes or the daemon restarts.

## What is not here yet

- Steam's store lookups (`IStoreBrowseService/GetItems`) for the apps
  appinfo names no art of.
- A provider may still name at most 8 pictures per copy (`MAX_REMOTE_ASSETS`
  in `trust.rs`); Steam's cover, hero, logo and icon in several sizes and
  languages will need that decided when Steam starts naming them.
- ICO icons are not accepted (only JPEG and PNG).
