# Game metadata and media sources (2026-12-05)

Where a public, open-source launcher with **no server of its own**, no telemetry and **no "bring your own API key" requirement** can get a game page (About text, tags, developer, publisher, release date, screenshots, trailers, art) in many languages, for games from Steam, Epic, GOG, Game Pass, Prism and local folders.

V = verified with a real request from a desktop (a handful of requests per source, no keys, no logins, no accounts), or read from the source's own page or repository. I = inferred or reported by others, not checked. Sample for coverage numbers: SteamSpy's top 30 of all time ("popular") plus 30 random Indie titles with 20k-100k owners and one small physics game ("indie"), 61 Steam app ids in all.

## 1. Short answer

- **Steam stays the main media source, but through a better door.** `IStoreBrowseService/GetItems` (keyless) answers up to ~250 apps per request, localized, with screenshots, trailers (`hls_h264` included), library hero, capsules and a BBCode description. One request instead of 250 `appdetails` calls, so the rate limit stops mattering.
- **Steam media can serve games bought elsewhere**: a crosswalk from Epic / GOG / Xbox / itch ids to a Steam app id gives most non-Steam games the same rich page. Two keyless crosswalks exist: **GOG gamesdb** (61/61 of the sample, English-only text, includes Epic app names and Xbox title ids) and **Wikidata** (59/61, CC0, good for popular games only beyond the ids).
- **Per-store sources fill the rest**: GOG product API (5 languages), Microsoft Store display catalog (localized, trailers as HLS/DASH), Epic's old content API (only games released before ~2024), itch.io `data.json` (no description).
- **Wikipedia** is a good About text in many languages, but only for well-known games (1 of 31 small indie titles has any article).
- **Keyed databases (IGDB, SteamGridDB, RAWG, MobyGames, ScreenScraper, TheGamesDB)** do not fit the core: each needs developer credentials (which means a server of ours) or a per-user key. They can be optional plugins later.
- **ludusavi manifest is fine**: it imports PCGamingWiki 2-4 times a day, with no gap around PCGamingWiki's August 2026 change, because it never used `cargoquery`.

## 2. Sources

### 2.1 Steam (keyless store endpoints)

| Endpoint | What it gives | Notes |
|---|---|---|
| `api.steampowered.com/IStoreBrowseService/GetItems/v1/?input_json=...` | Name, short description, full description (BBCode), tag ids, categories, release dates (incl. leaving Early Access), assets (`header`, `library_capsule`, `library_hero`, `main_capsule`, `page_background`, 1x and 2x), screenshots (all-ages and mature separated), trailers (`dash_av1`, `dash_h264`, `hls_h264`, microtrailers webm/mp4), review summary | **V**: keyless, HTTP 200. One request for all 61 sample games: 61/61 with trailers, screenshots and library hero. Localized short description (differs from English) for 38/61 in Russian, 42 Simplified Chinese, 41 Japanese, 39 German, 33 Brazilian Portuguese; the rest fall back to English. **I**: ~250 apps per call (third-party reports), tag names need a separate lookup (`IStoreService/GetTagList` or a cached table). Undocumented, used by the Steam store itself. |
| `store.steampowered.com/api/appdetails?appids=&l=` | Same kind of data, one app per call; DLC list; movies | **V**: works, `l=japanese` gives Japanese text. **I**: ~200 requests per 5 min per IP, soft throttling (`success: false` or 429, no `Retry-After`). This is what the daemon uses now (`net.rate_limited` seen). |
| `store.steampowered.com/api/storesearch/?term=&l=&cc=` | Search by name, returns app ids and tiny capsules | **V**: works, localized. Already used by `identify.rs` for "Is this X?". |
| `ISteamApps/GetAppList/v2` | Full app list | **V: gone, 404** ("Method not found"). `IStoreService/GetAppList` needs a key (**V**: 403 without). |
| SteamSpy `steamspy.com/api.php` | Owner estimates, tags with votes, languages list, genre lists | **V**: keyless, works. One-person project, estimates only, unclear licence. Not needed for pages; useful for research sampling. |
| Images and video CDN (`shared.akamai.steamstatic.com`, `video.akamai.steamstatic.com`) | Files | **V**: plain HTTPS, no auth. |

Terms (**V**, `steamcommunity.com/dev/apiterms`): the Web API terms allow distributing "Steam Data" to end users for their personal use through your application; Valve can stop access at any time, and then all cached copies must be deleted. The store endpoints above are not documented as part of that API, so there is no promise at all (**I**). Art and trailers belong to the publishers; a launcher showing them on a page for a game the user owns is what Playnite, Heroic and Steam's own client do (**I**). No attribution format is required by the text I could read; showing "Steam" as the source is cheap and honest.

### 2.2 GOG gamesdb (the id hub GOG Galaxy uses)

- `https://gamesdb.gog.com/platforms/<platform>/external_releases/<id>`, e.g. `platforms/steam/external_releases/292030`, `platforms/epic/external_releases/Min` (Epic app name as legendary knows it).
- Gives: `releases` (every store id of the same game: steam, epic, gog, xboxone, psn, origin, battlenet, uplay, itch, humble, winstore, nswitch and ~30 more), title, summary, genres, themes, game modes, aggregated rating, first release date, developers, publishers, series, screenshots, artworks, vertical cover, background, logo, square icon, YouTube video ids.
- **V**: keyless, 61/61 sample games found by Steam id (30/30 popular, 31/31 indie); 60/61 with screenshots, 44/61 with videos, 60/61 with cover. Cross-store ids seen in the sample: Xbox 31, Epic 18, Humble 26, GOG 8, itch 8, Windows Store 7. Lookup by Epic app name works (`epic/Min` -> Hades). Images from `images.gog.com` with a `{formatter}`/`{ext}` template (jpg and webp both answered).
- **V**: text is **English only** (`*` and `en-US` keys in every sample game). Videos are YouTube ids, not files.
- **I**: undocumented, no public terms, no published rate limit (61 requests at 1 per second were all fine). Known from Galaxy's logs since 2019 (gogcom/galaxy-integrations-python-api issue #10). GOG could close it any day; it has been stable for years.
- Use: **the crosswalk** (find the Steam app id for an Epic/GOG/Xbox game), plus an English fallback text and art for games not on Steam.

### 2.3 GOG product API

- `api.gog.com/products/<id>?expand=description,screenshots,videos&locale=` (v0) and `api.gog.com/v2/games/<id>?locale=` (v2, richer: developers, publishers, tags, age ratings, localizations).
- **V**: keyless. Localized description in **English, German, French, Russian, Simplified Chinese** (Polish title only); Japanese, Spanish, Portuguese, Korean fall back to English. Screenshots on `images.gog.com`; videos are YouTube embeds.
- `catalog.gog.com/v1/catalog?query=like:<name>` searches (**V**, 200).
- **I**: unofficial (community docs at gogapidocs), no terms for third parties, but legendary-style tools (gogdl, Heroic) depend on it. Only covers games sold on GOG.

### 2.4 Wikidata (CC0 id hub)

- SPARQL `query.wikidata.org` or `wbgetentities`. Properties: Steam P1733, GOG P2725, Epic P6278 (store slug, e.g. `hades`, not the legendary app name), Microsoft Store P5885, IGDB P5794, MobyGames P11688, RAWG P9968, PCGamingWiki P6337, SteamGridDB P12561, LaunchBox P7785, ScreenScraper P7756, itch.io URL P7294, Humble P4477. Plus Wikipedia sitelinks per language.
- **V coverage on the sample** (found by Steam id): popular 30/30, indie 28/31. Other ids among found items: IGDB 29+28, PCGamingWiki 29+25, SteamGridDB 30+26, RAWG 30+23, MobyGames 29+21, Microsoft Store 20+4, Epic 12+6, GOG 6+2. Wikipedia article: popular games en 30, ru 30, es 29, fr 29, de 28, ko 28, pt 28, zh 27, ja 23; **indie: 1 of 28 in any language**. Image P18 and video P10 almost never set (useless for media).
- **V totals**: 133,224 items with a Steam id; only 4,898 with an Epic id, 6,283 GOG, 6,694 Microsoft Store. So Wikidata is strong from Steam outward, weak as a way in from Epic/GOG/Xbox. gamesdb is better for that direction.
- Licence: data CC0, no attribution required (crediting it is still nice).
- **V (2026 changes)**: global API rate limits since March 2026, fully enforced since 15.06.2026: roughly 200 requests/min with a proper User-Agent, ~10/min without one; a missing or generic User-Agent gets 403. The User-Agent must name the tool and a contact URL. The SPARQL service has its own limits (**I**: 60 s query time per minute per client).

### 2.5 Wikipedia REST (About text per language)

- `https://<lang>.wikipedia.org/api/rest_v1/page/summary/<title>` gives a plain-text lead extract, the Wikidata item id and a thumbnail. Title comes from Wikidata sitelinks.
- **V**: Russian summary for Hollow Knight, 200. Coverage: see Wikidata above (popular games yes in most first-wave languages, small indie no).
- Licence: text CC BY-SA 4.0. **The window must show** the article title, a link to the article and the licence (e.g. "From Wikipedia, CC BY-SA 4.0"), and the cached text stays under CC BY-SA. **Thumbnails of games on Wikipedia are usually non-free covers or logos used under fair use: do not cache or show them.**
- **V (2026 changes)**: same global rate limits as Wikidata. The API Portal (`api.wikimedia.org`) closed in June 2026; its endpoints keep working for now and get replacement URLs between July 2026 and June 2027, with months of notice before they stop. Use the per-wiki `rest_v1` or Action API, not `api.wikimedia.org`.

### 2.6 Microsoft Store / Xbox / Game Pass

- `displaycatalog.mp.microsoft.com/v7.0/products?bigIds=<productId>&market=US&languages=ru-RU,neutral&fieldsTemplate=details`.
- **V**: keyless. Forza Horizon 5 in Russian: localized title, short and long description, developer, publisher, original release date, user rating, 29 images (BoxArt, Poster, SuperHeroArt, TitledHeroArt, Screenshot, ...), 3 trailers in `CMSVideos` with DASH and HLS URLs on a Microsoft CDN.
- `catalog.gamepass.com/sigls/v2?id=<list>&language=&market=` lists Game Pass catalogs (**V**, 200).
- **I**: undocumented, used by the Store app and xbox.com; no terms for third parties. The product id must come from the user's install (package family name -> product id) or a crosswalk.

### 2.7 Epic

- What legendary uses: `catalog-public-service-prod06.ol.epicgames.com/catalog/api/shared/namespace/<ns>/bulk/items` **with the user's Epic session** (**I**, from legendary's code). Gives title, description, key images (`DieselGameBox`, `DieselGameBoxTall`, `Thumbnail`, logos), developer, release info. No screenshots or trailers. Fine for us when the user has logged in through legendary: per-user auth that the user already did, not a key.
- Old keyless content API `store-content-ipv4.ak.epicgames.com/api/<locale>/content/products/<slug>`: **V** localized (Russian About text for Hades) with gallery images, but **only older products**: Alan Wake 2, Hogwarts Legacy, Satisfactory, Fortnite 200; Balatro, Hades II, Kingdom Come: Deliverance II 404. It looks frozen.
- New store GraphQL (`store.epicgames.com/graphql`) refused a plain request (**V**, 400) and is behind Cloudflare; `graphql.epicgames.com` is gone (**V**, 404). Do not build on these.
- Practical answer for Epic: app name from legendary -> gamesdb -> Steam app id -> Steam media; else legendary's catalog (text and key images) for the rest.

### 2.8 itch.io

- `https://<user>.itch.io/<game>/data.json` (**V**, keyless): title, cover, screenshots, tags, authors, price. **No description, no video.**
- Full API needs a per-user key (OAuth or API key from the user's account). The itch app's own data is per user.
- gamesdb and Wikidata (P7294) map some itch games to Steam ids.

### 2.9 Keyed databases (not usable in the core without a server or per-user key)

| Source | Gives | Auth | Terms and licence | 2025-2026 |
|---|---|---|---|---|
| IGDB (Twitch/Amazon) | Huge DB: summaries (English), covers, screenshots, artworks, YouTube ids, dates, ratings, alt names, external ids | Twitch app client id **+ client secret** (client credentials flow); the secret cannot ship in an open-source client, so it needs our server or each user making a Twitch app with 2FA | Free for **non-commercial** use under the Twitch Developer Services Agreement; commercial needs a partnership. ~4 req/s | No change found. **V**: Wikidata has IGDB ids for 57/59 sample games, so an IGDB plugin would match easily. |
| SteamGridDB | Community art: grids, heroes, logos, icons | Per-user API key (free account) | **I**: site terms (2019) say personal, non-commercial, no automated use; the API v2 is nonetheless used by Playnite, Heroic 2.21 (2026) and Lutris with user keys | **V**: 401 without a key. Wikidata has its ids (56/59). |
| RAWG | Descriptions (English), screenshots, ratings, stores, dates | Per-project key, 20k requests/month | Free tier needs a **link to RAWG on every page using the data**; commercial use wording contradicts itself between pages | **I**: reported down (Cloudflare 522) on 2026-11-10; **V**: answers 401 without a key today. |
| MobyGames | Descriptions, covers, screenshots, credits | Paid key: Hobbyist $9.99/mo non-commercial, Bronze $99.99/mo commercial | Paid only since 2024-2025 (free early access ended) | Not usable. |
| LaunchBox Games DB | Text (English), dates, ratings, image list (box art, screenshots, banners) for PC and retro | None: daily `Metadata.zip`, **V** 111 MB, last modified 2026-12-04, Cloudflare | **I**: no licence or terms published; only a ~10-year-old forum post saying the data is free for any application | Wikidata LaunchBox ids: 6/30 popular, 0/28 indie in the sample (**V**), so weak for modern indie. Too big and unlicensed for the core. |
| ScreenScraper | Retro/ROM-focused media | Developer id + password **and** a member account per request | Developer credentials issued on their forum; open-source frontends struggle with shipping them | **V**: 403 without credentials. Only relevant for a future emulation plugin. |
| TheGamesDB | Retro and PC, English | Per-project API key | | **V**: 418 without a key. |

### 2.10 PCGamingWiki and the ludusavi manifest

- **V** (PCGamingWiki news, 30.08.2026, and project changelogs): anonymous `cargoquery` disabled (HTTP 200 with `permissiondenied`), Cargo tables renamed (`Infobox_game` -> `Game`, store ids moved to `StoreKeys`), Cloudflare challenges on some networks. Cargo now needs a MediaWiki bot password with the Cargo grant, i.e. an account. Data is CC BY-NC-SA.
- **V**: the ludusavi manifest is still updated: "Import recent changes from PCGamingWiki" commits every day, 2-4 a day through 23.08-30.08 and after, last one 2026-12-05 05:26 UTC; `manifest.yaml` on the `data` branch is ~17.8 MB with an ETag. Reason (**V**, `src/wiki.rs`): it reads `list=recentchanges`, `list=categorymembers` and `action=parse&prop=wikitext`, not `cargoquery`, so the change did not touch it. Risk (**I**): if PCGamingWiki puts the parse API behind a login or Cloudflare too, the manifest would stall; it also depends on one maintainer, a single point of failure. Our layers (Steam Auto-Cloud first) already cover the most common case.

## 3. Recommended scheme

### 3.1 Identity first: one Steam app id for as many games as possible

Every game in the library gets a set of known ids (`steam`, `gog`, `epic` app name, `xbox` product/title id, `itch`, local) and, if we can find one, a **media Steam app id**. Order:

1. The store gives it directly (Steam games; GOG and Epic installs sometimes carry it).
2. **gamesdb** by the store's own id (`platforms/epic/external_releases/<appName>`, `gog/...`, `xboxone/...`): read the `steam` release.
3. **Wikidata** by the store's id property (P6278 slug, P2725, P5885), when gamesdb has nothing.
4. Local and manual games: the existing "Is this X?" Steam store search by name (`identify.rs`), confirmed by the user. Never a silent guess.
5. No match: the game stays without a Steam id; it gets the store's own data or nothing.

The crosswalk is cached for long (30 days, refreshed in the background), because ids do not change. A wrong link (DLC, demo, remaster with a different id) must be fixable by the user in the game's menu, and the choice is stored and wins over every source.

### 3.2 Page content, by priority

| Field | 1st | 2nd | 3rd |
|---|---|---|---|
| About text, in the window's language | Steam `GetItems` in that language (if it differs from English) | The game's own store in that language (GOG v2 for en/de/fr/ru/zh, Microsoft Store, Epic catalog via legendary) | Wikipedia summary in that language (with CC BY-SA credit) |
| About text, English fallback | Steam English | Store's English | gamesdb summary |
| Tags, developer, publisher, release date | Steam `GetItems` | Store's own | gamesdb |
| Screenshots, hero, capsules | Steam `GetItems` | Store's own (GOG, Microsoft Store, Epic key images, itch `data.json`) | gamesdb images |
| Trailer | Steam `hls_h264` (as today) | Microsoft Store `CMSVideos` HLS (same downloader rules: HTTPS, known hosts, size caps) | none (YouTube links from GOG/gamesdb are not playable without scraping YouTube; do not) |
| Logo | Steam `logo.png` asset | gamesdb `logo` | none |

When the text falls back to another language, say so quietly ("Описание на английском") rather than pretending.

### 3.3 Fetching and caching

- Replace per-game `appdetails` with **batched `GetItems`**: one request for up to ~250 games per language, so a library of 400 games is 2 requests instead of 400. Keep `appdetails` only for what `GetItems` lacks (DLC list) and as a fallback if `GetItems` changes.
- Cache everything in the daemon (it already does for trailers): text and ids as rows next to the library index (rebuildable, like `asobia-store`), images as files with a size cap like the trailer cache. Text: refresh after 7-14 days or when the store says the app changed (`assets.last_modified`, `t=` in asset URLs). Crosswalk: 30 days. Failures: back off per source (as the trailer store does), never retry in a loop.
- A proper User-Agent with the project name and repository URL for Wikimedia (required) and everyone else (polite). No personal data in requests; the language and the game id are all we send.
- The network switch: one setting per source group ("Steam store", "other stores", "Wikipedia/Wikidata", "GOG gamesdb"), in the future setup wizard (D11).
- Credits in the window: a small "Source: Steam / GOG / Microsoft Store / Wikipedia (CC BY-SA 4.0)" line under the About text, linking to the page. Wikipedia's is mandatory, the rest are honest.

### 3.4 Later, as plugins (not core)

- IGDB, SteamGridDB, RAWG for users who want them and bring their own key; the plugin system already isolates keys and terms. Wikidata already has their ids, so matching is free.
- Our own **static** mirror is possible without a server: a CI job (GitHub Actions) could build a compact crosswalk file (Steam <-> Epic <-> GOG <-> Xbox ids from Wikidata CC0 plus gamesdb) and publish it as a release asset, downloaded like the ludusavi manifest. Only Wikidata's part is safely redistributable (CC0); gamesdb has no licence, so a published dump of it is not.

## 4. Risks

| Risk | Effect | Mitigation |
|---|---|---|
| All Steam store endpoints are undocumented; Valve already removed `GetAppList` v2 | Pages lose rich data for most games | Cache keeps old pages; two Steam doors (`GetItems`, `appdetails`); store-specific sources as the next layer |
| gamesdb is internal to GOG Galaxy, no terms, could close or rate-limit | Epic/Xbox -> Steam crosswalk weakens | Wikidata as second crosswalk (weaker for Epic); cached crosswalk survives an outage; user's manual link |
| Wikipedia text CC BY-SA, images non-free | Licence breach if shown without credit or with the thumbnail | Credit line required; never use Wikipedia images |
| Wikimedia rate limits and UA rules (2026) | 403/429 | Proper User-Agent, batching, long cache; per-user limit is 200/min, enough for one person's library |
| Microsoft Store and Epic content APIs are undocumented; Epic's old one is frozen | Missing data for new Epic games | gamesdb -> Steam for Epic; legendary's authenticated catalog for the rest |
| Language coverage: Steam localizes only ~55-70% of the sample per language | Mixed languages on a page | Show which language the text is in; fall back by a fixed order; Wikipedia helps for popular games |
| Wrong match (demo, DLC, remaster, soundtrack app ids) | Wrong page | Filter by type `game` in `GetItems`; ask "Is this X?" for name matches; user override wins |
| PCGamingWiki tightening further | ludusavi manifest could stall | Steam Auto-Cloud layer first; the manifest is cached and keeps working when stale |

## 5. Not verified

- `GetItems` limits: the ~250 ids per request and any rate limit are third-party reports; I sent one request of 61 ids per language (6 in all).
- gamesdb rate limits, terms and long-term stability: no official documentation exists.
- Epic's authenticated catalog API: read from legendary's behaviour as reported, not called (no login).
- IGDB, SteamGridDB, RAWG, MobyGames, ScreenScraper, TheGamesDB: no keys used, so their data quality and limits are from their docs and other projects, not tested. SteamGridDB's current terms page was not read directly.
- LaunchBox: only the headers of `Metadata.zip` were fetched, the file was not downloaded.
- Microsoft Store: one product checked; how to get the product id from an installed Game Pass game is not covered here.
- Whether Qt Multimedia plays Microsoft's HLS trailers through our downloader (Steam's `hls_h264` path is proven, Microsoft's is not).
- Wikidata SPARQL query-time limits: from Wikimedia docs, not hit.
