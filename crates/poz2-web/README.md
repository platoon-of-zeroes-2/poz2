# poz2-web: the POZ2 website

`poz2-web` is one static binary (musl) that serves the project homepage, a private
bug-report form and the project's known issues at the address you host it on, shows the ladder of the `poz2-server` beside it,
lets players link their key to a Steam account, and doubles as the triage CLI agents run on the server. No login: an open form with rate limits, a honeypot field and strict upload
checks.

## What it serves

| Route | What |
| --- | --- |
| `GET /` | the project homepage (`src/assets/home.html`, `app.css`; everything is embedded in the binary, no CDN). With `build`, `map`, `army` or `report` in the query it answers 303 to `/bugs` with the same query: the game's Report Bug button opens `/?build=...` |
| `GET /bugs` | the bug-report form, and Known Issues & Fixes under `#board` (`index.html`, `app.js`) |
| `GET /fonts/{file}` | the typefaces (WOFF2) and their license, kept by browsers for a year |
| `POST /api/reports` | new report, `multipart/form-data`; every other method answers 404 |
| `GET /api/issues` | the project's GitHub issues, as JSON (see [Known issues](#known-issues)) |
| `GET /ladder` | the leaderboards and recent matches (`ladder.html`, `ladder.js`, embedded as well) |
| `GET /api/ladder` | one leaderboard, as JSON |
| `GET /api/ladder/player?name=...` | one player's ratings and last matches, as JSON |
| `GET /api/matches` | recent matches, as JSON |
| `GET /encyclopedia[?unit=...]`, `[?a=...&b=...]` | every unit, or two of them compared (`encyclopedia.html`, `encyclopedia.js`; see [Encyclopedia](#encyclopedia)) |
| `GET /api/encyclopedia/units` | all units as they are fielded, with their curves, as JSON |
| `GET /api/encyclopedia/units/{id}` | one unit in every stance, as JSON |
| `GET /api/encyclopedia/duel?a=...&b=...` | twenty simulated fights, as JSON |
| `GET /link[?pubkey=...&name=...&ts=...&sig=...]` | where a player links a key to a Steam account (`link.html`) |
| `GET /auth/steam?pubkey=...[&name=...&ts=...&sig=...]`, also as `/link/start` | 303 to Steam's sign-in page |
| `GET /auth/steam/callback` | where Steam sends the player back to; links the key and confirms it |
| `GET /api/identity/status?pubkey=...` | what is known about a key, as JSON |
| `GET /admin/stats`, `GET /api/admin/stats` | the maintainers' [statistics](#statistics), with the update token only; else the 404 of an unknown path |
| `GET /healthz` | `{"ok":true,"service":"poz2-web"}` |

Reports are private. No HTTP endpoint shows, changes or deletes one or its files: anybody can
send a report, and its screenshots and logs may hold private things. Triage happens only through
the CLI on the host; a confirmed bug gets a GitHub issue, and that is public.

The navigation bar and the footer are written once, in `src/http.rs`, and take the place of
`<!--nav-->` and `<!--footer-->` in each page. With client releases on, the homepage also
shows the version `manifest.json` names; without one the badge is left out.

Headings are set in Barlow Condensed and text in Barlow, both under the SIL Open Font License
(`src/assets/fonts/`, compressed with `woff2_compress`) and both served by this binary: no page
asks another host for anything. Browsers never ask for a font again, so a changed one needs a new
file name. With a `main-menu.jpg` in `--media-dir` the homepage's headline stands in front of it.
`.hero-image` in `app.css` crops away the menu on its left quarter and the buttons along its
edges: look at it again when that picture changes.

The pages keep CSS and JS in separate embedded files so its Content-Security-Policy can be
`script-src 'self'` with nothing inline. Every user string reaches the page through
`textContent`. A new tab on the bug desk needs one `<button class="tab" data-tab="x">` and
one `<section id="tab-x">`.

## Known issues

A thread of `serve` asks GitHub every 5 minutes for all issues of `platoon-of-zeroes/poz2`,
without pull requests. Visitors read the server's copy, so they never cost a GitHub request.

`GET /api/issues` answers `{"issues", "updated_at", "stale"}`, the latest change first, and may be
cached for a minute. An issue has `number`, `title`, `state` (`open`, `closed`), `state_reason`
(`completed`, `not_planned`, `duplicate`, `reopened` or `null`), `labels` (`name`, and `color` as
six hex digits or `null`), `html_url`, `updated_at`, `comments` and `excerpt` (the start of the
text, without Markdown). Authors are left out. All of it is text strangers may have written: put
it in a page as text only.

- **Requests.** An unchanged list costs one conditional request (`If-None-Match`), a changed one a
  request per 100 issues and pull requests, at most 5; what was updated longest ago falls off
  after that. GitHub allows 60 an hour without a token. `--github-token-file` names a file with
  one (one line, mode 0640) for more; it needs no permissions, because the issues are public.
- **Outages.** The last good list is kept in `<data-dir>/github_issues_cache.json`. It shows at once
  after a restart. While GitHub does not answer it stays, with `"stale": true` and the time of the
  last good check in `updated_at` (`null` before the first one).

## Ladder

`/ladder` and its three endpoints show what `poz2-server` keeps in its data folder:
`ladder.json` and `match_history.json`. They only read. `serve --ladder-dir` names that folder
(default `/var/lib/poz2`); with an empty value (`--ladder-dir ""`) the four routes answer 404
like any unknown path.

| Endpoint | Parameters, all optional unless marked | Answer |
| --- | --- | --- |
| `GET /api/ladder` | `mode` (`1v1`, `2v2`, `3v3`, `4v4`; default `1v1`), `faction` (`soviet`, `german`, `aef`, `west_german`, `british`; default: all armies in one board), `search` (part of a name, or `Name#1234` for one player), `limit` (default and most 100) | `{"mode", "faction", "rows", "newcomers"}` |
| `GET /api/ladder/player` | `name` (a name or `Name#1234`) or `pubkey` (64 hex, counts for more), one of them required; `limit` (matches; default 20, most 50) | `{"name", "display_name", "player_id", "discriminator", "player", "best_position", "ratings", "matches", "coh2_boards", "coh2_recent_matches", "candidates"}` |
| `GET /api/matches` | `mode`, `name` (a name or `Name#1234`), `limit` (default 20, most 50) | `{"matches"}`, newest first |

**Names.** Players may share a display name. The tag tells them apart: the public player ID (the
first 16 hex digits of the SHA-256 of the raw key) read as one number, modulo 10,000, as four
decimal digits (`poz2_version::discriminator_from_pubkey`). Whoever takes a new key gets a new
tag. Every player in `rows`, `newcomers`, `ratings`, `candidates`, a match's `players`, and
`player` has:

| Field | What |
| --- | --- |
| `name` | ready to show, and to ask with: `Name#1234` when more than one player of that name has a finished automatch here or a linked Steam account, else the bare name. Asked with `pubkey`, that player's own name is always bare. If two of one name have the same tag, it is `Name#<player ID>` |
| `display_name` | the bare name |
| `player_id` | the public player ID, or `null` for a player who has proved no key |
| `discriminator` | the four digits, or `null`; also there when `name` does without |

Asked for a player by a bare name that several have, `/api/ladder/player` answers with `candidates`
(best rated first, at most 20, with `verified`, `country_code` and `global_elo`), `player` `null` and the lists
empty; `/api/matches` answers with the matches of them all. `candidates` is empty otherwise. Case
and blanks do not count in a name or tag. The public key itself is in none of the answers: the game
invites players by it.

Rows and results belong to a key (`pubkey_hex` and `player_keys` in the files). Those without one,
from before v0.99, count for the player who holds the name: linked before unlinked, then whoever
linked first. `poz2-server` writes the keys in by the same rule when it starts.

Beside the rating itself, each row of `rows` and `ratings` has:

| Field | What |
| --- | --- |
| `verified` | the player has linked a Steam account |
| `country_code` | two letters or `null` |
| `global_elo` | the player's Elo over all armies and queues, weighted by games played |
| `coh2_imported_rank` | rank 1 to 20 on CoH2's own ladder or `null`; verified players only |

`newcomers` lists the linked players no board shows yet, because they have not finished an
automatch here (highest CoH2 rank first; `search` and `limit` apply, `mode` and `faction` do
not). `player` is the player when they have linked Steam, or `null`. Both have `verified`,
`country_code` and `coh2_imported_rank`.

`coh2_boards` and `coh2_recent_matches` are what a linked player brought along from CoH2, as
they stand in `identities.json` (see below); empty for everybody else. `/ladder` shows the
boards as a table and puts the matches among the POZ2 ones, each tagged with its game.

All of this comes from `identities.json` in the same folder, read again when it changes. If it
is missing or damaged, the boards show without it.

An unknown mode or army, or a missing `name`, answers 400. Too many requests from one address
answer 429.

## Encyclopedia

`/encyclopedia` shows every unit of the five armies: what it costs, what it can take and what its
guns do over range, at any veterancy, behind any cover and with soldiers missing. Two units can be
compared and sent into a duel.

The site has no game files and may not publish any, so its figures come from one of two places:

* **Retail's numbers**, out of a stats file: `poz2 export-encyclopedia-stats --out <file>` reads
  them from an installed game, `serve --stats-json <file>` (or `POZ2_WEB_STATS_JSON`) shows them. The
  file holds numbers and the names of blueprints, none of the game's texts, names or icons
  (`poz2_sim::stats_export`); units go by the names POZ2 has for them, so their addresses are the same
  in both modes. It is made from somebody's own copy of the game: **never commit it.** It is read
  once, when the server starts.
* **Estimates** without one: `ArmyStatsDb::defaults()`, the tables POZ2 falls back on without an
  installation. Many units in there borrow the figures of a relative, and nearly none has veterancy
  bonuses. The page says so at the top, and names for each unit whose figures it shares.

`source` in `/api/encyclopedia/units` is `retail` or `offline_estimates`. A stats file that is
missing, broken or of another format is logged, the page shows estimates and says so, and the rest
of the site runs on. Export the file again after an update of POZ2 that changes
`OFFICIAL_VANILLA_STATS_HASH`; until then the site goes on with the old one and logs a reminder.

The math is `poz2_sim::field_manual`, which the game's own Encyclopedia uses as well, and
`poz2_sim::duel_sim`. The page computes nothing: it picks a stance out of
`/api/encyclopedia/units/{id}`. Armies' emblems and the roles' signs are plain shapes drawn by
`encyclopedia.js`. All units are worked out once, when the server starts.

| Address | Query |
| --- | --- |
| `/encyclopedia` | `unit`, `vet` (0 to 3, OKW 5), `cover` (`open`, `light`, `heavy`), `models` |
| `/encyclopedia`, `/api/encyclopedia/duel` | `a`, `b`, and for either side `vet_a`, `cover_a`, `models_a`; `range` in whole metres from 1 to 80 (default 15) or `closing` |

An id is the army (`soviet`, `ostheer`, `usf`, `okw`, `british`) and the unit, as in
`soviet_conscripts`; the stem of a unit's blueprint works too. Ids come from the units' names, so
renaming one breaks its links.

A duel costs processor time, so it is fenced in: always 20 fights, two duels at a time, 8 seconds
at most (then 503, and the fights stop), 12 a minute for an address and 300 in ten minutes for the
site (then 429). A duel that has been fought before is answered from memory and costs nothing.

## Linking a Steam account

A player is an Ed25519 key made by the game. The game opens
`/link?pubkey=<64 hex>&name=<display name>&ts=<unix seconds>&sig=<128 hex>`; the page shows the Player ID to compare with the
game and a button to Steam. After the sign-in (Steam OpenID 2.0, no password or API key here)
the key is written to `<ladder-dir>/identities.json` (schema `poz2.identities.v1`, shared with
`poz2-server`; fields this side does not know are kept).

- **Standings.** The Steam name, country and best automatch rank come from Relic's public API.
  The rank is the best one held now, else the best ever held, over the 1v1 to 4v4 boards
  (no arranged teams, custom or AI games). Its Elo is `760 + 60 * (rank - 1)`: rank 14 is 1540.
  The first import stays. If Relic does not answer, linking works without.
- **CoH2 record.** Every linking also stores the player's automatch boards with games on them
  and the latest matches (at most 30), and linking again refreshes them. What Relic does not
  answer stays as it was. The matches come from `getRecentMatchHistoryByProfileId`; Relic has
  switched off the older `getRecentMatchHistory`.

  | List | Fields of an entry |
  | --- | --- |
  | `coh2_boards` | `mode` (`1v1` to `4v4`), `army` (`Soviet`, `Wehrmacht`, `USF`, `OKW`, `British`), `rank` (1 to 20) and `leaderboard_rank` (both absent when not ranked now), `best_rank` (1 to 20, absent if never ranked), `wins`, `losses`, `streak` (negative for losses), `drops`, `disputes` |
  | `coh2_recent_matches`, newest first | `match_id`, `started_epoch_secs`, `finished_epoch_secs`, `map_name`, `mode` (`1v1` to `4v4`, `AI`, `Custom`), `army`, `won`, `duration_secs`, `source` (`coh2`) |

- **Lost key.** Signing in with a Steam account that already has a key moves its name, rank and
  CoH2 record to the new key and sets `revoked` on the old one. Their rating here follows.
- **Names.** Any number of players may have one name, linked or not; the page tells a player
  whose name is shared what their `Name#1234` is. Without a name of their own they get the Steam
  name, else `Player <id>`. Linking the same key again with another name renames it.
  `Commander` is what a game without a name plays as: in a link it counts as no name, and
  nobody is linked under it, whatever they are called on Steam.
- **Keys.** A key that belongs to one Steam account cannot be linked to another (409).
- **Proof of the key.** Public keys are not secret, so the game signs its links: `sig` is the
  key's Ed25519 signature of `poz2-link-v1:<pubkey>:<ts>` (`poz2_version::link_proof_message`).
  The pages then say "Client key signature verified". A link with only one of `ts` and `sig`,
  with a `ts` more than 15 minutes off, or with a signature that does not fit answers 400. A
  link without both, such as a key pasted by hand, works and proves nothing about the visitor.
- **Country.** Steam's country counts first, else the one `poz2-server --geoip-csv` found.

Each sign-in has a random state token that works once, for 10 minutes, in the browser that
started it (cookie `poz2_link`). At most 4096 are open at once, and one address may start 20
per 10 minutes. `/auth/steam` opened from another site leads to `/link` first.

`serve --public-url https://poz2.org` sets the address Steam sends players back to. Set it
behind a proxy: without it the request's `Host` counts (`https`, unless `X-Forwarded-Proto`
says `http` or the host is this machine), and without a usable `Host`, `https://poz2.org`.
A player who opens the site under another name than `--public-url` cannot finish a sign-in, so
redirect names like `www.` to it. With `--ladder-dir ""` all four routes answer 404.

`GET /api/identity/status` answers `{"linked", "verified", "revoked", "player_id",
"discriminator", "display_name", "steam_linked", "steam_name", "coh2_imported_rank", "coh2_imported_elo"}`, never
the Steam ID. A replaced key has `"revoked": true` and nothing else about its owner. A `pubkey`
that is not 64 lower-case hex digits answers 400. It shares the ladder's rate limit.

HTTPS to Steam, Relic and GitHub needs a CPU with AES and AVX2 (virtual machines: CPU type `host`);
the site logs a warning at start without them.

## Submission rules

- Form fields: `reporter` (optional, 40 chars, the page remembers it), `category`,
  `severity`, `army` (optional), `map` (optional, 80), `build` (optional, 64; the page fills
  `build`, `map` and `army` from `?build=...&map=...&army=...`), `title` (required, 140),
  `description` (required, 6000), `expected` (optional, 2000), files under `files`.
- Up to 4 files. PNG, JPEG and WebP up to 8 MB each, recognised by magic bytes only (an
  HTML file named `.png` is refused); `.log` / `.txt` up to 4 MB and valid UTF-8;
  `.coh2rep` up to 4 MB. Stored names are rebuilt as `<n>-<safe-stem>.<detected-ext>`.
- Bodies over 20 MB answer 413.
- Limits: 10 attempts per 15 minutes per address (429), and 60 saved reports per hour for
  the whole site. The address comes from `X-Real-IP`, then the leftmost `X-Forwarded-For`,
  trusted only from a private peer (the reverse proxy). Addresses are never stored.
- A filled honeypot field (`website`) answers `{"ok":true,"id":"RPT-0000"}` and stores
  nothing.

## Storage

`<data-dir>/RPT-0001/report.json` plus `attachments/`. IDs are sequential; the next one is
taken under a mutex and the folder is claimed with `create_dir`, so writers never collide.
Attachments are written first and `report.json` last (temp file, fsync, rename), so readers
never see half a report. `update` rewrites `report.json` the same way. Report fields: `id`,
`created_at`, `reporter`, `category`, `severity`, `map`, `army`, `build`, `title`,
`description`, `expected`, `status` (`new`, `triaged`, `in_progress`, `fixed`, `wontfix`),
`bug_id`, `fixed_in`, `triage_note`, `updated_at` (after the first update), `attachments`.

## CLI

```sh
poz2-web serve  --bind 0.0.0.0:8080 --data-dir /var/lib/poz2/bugs [--ladder-dir /var/lib/poz2] [--public-url https://poz2.org] [--github-token-file <file>] [--stats-json <file>]
poz2-web list   [--status new] [--json]
poz2-web show   RPT-0001
poz2-web update RPT-0001 [--status fixed] [--bug-id BUG-179] [--fixed-in <sha>] [--note "..."]
poz2-web delete RPT-0001
poz2-web stats  [--ladder-dir /var/lib/poz2]      # the statistics, as JSON
```

`--data-dir` defaults to `/var/lib/poz2/bugs`. An empty value (`--note ""`) clears a
field. From the desktop, `scripts/poz2-bugs` wraps these over SSH (`list`, `pull`,
`show`, `mark-triaged`, `mark-progress`, `mark-fixed`, `mark-wontfix`, `delete`); `pull`
copies reports and attachments to `/tmp/poz2-bug-inbox/` and prints a markdown summary.

## Client releases (Milestone 67)

`serve --releases-dir /var/lib/poz2/releases --update-token-file /etc/poz2/update.token`
turns on the token-gated endpoints of the game's launch auto-updater
(`crates/poz2-render/src/updater.rs`):

| Endpoint | Answer |
| --- | --- |
| `GET /api/update/manifest` | `<releases-dir>/manifest.json`, `application/json`, `no-store` |
| `GET /api/update/signature` | `<releases-dir>/manifest.json.sig`, `text/plain`, `no-store` |
| `GET /api/update/download/{windows,linux}` | the file the manifest names for that platform, streamed, exact `Content-Length`, `nosniff`, `no-store` |

They require the header `X-POZ2-Update-Token` to equal the token file's contents
(trimmed, compared in constant time). Without both flags, or with a missing or wrong
header, an unknown platform, another method or a missing file, they answer the same 404
as any unknown path, so a scanner cannot tell they exist. The public pages never link to
them. A missing token file only switches the feature off (logged, token never printed);
the bug site keeps running. Manifest file names must be plain base names
(`[A-Za-z0-9._-]`, no `..`, no leading dot) and regular files (no symlinks).

The same two flags turn on the public downloads, which need no token:

| Endpoint | Answer |
| --- | --- |
| `GET /download/{windows,linux}` | the build under a clean file name, `public, max-age=300` |
| `GET /download/manifest.json` | `manifest.json` byte for byte, `application/json`, `public, max-age=60` |
| `GET /download/manifest.json.sig` | its Ed25519 signature (128 hex digits), `text/plain; charset=utf-8`, `public, max-age=60` |

A client checks the signature over the manifest's bytes with its built-in release key, then the
build's size and SHA-256 against the manifest. The three files are fetched and cached apart, so
for a few minutes around a publish they may not belong together: a client treats a mismatch as
"try again later". A missing or malformed file answers the plain 404.

One-time server setup (as root):

```sh
install -d -m 0755 -o poz2 -g poz2 /var/lib/poz2/releases
install -d -m 0750 -o root -g poz2 /etc/poz2
install -m 0640 -o root -g poz2 <token file> /etc/poz2/update.token
```

Publishing a build: `scripts/publish-release.sh` (hashes, writes `manifest.json`, uploads
binaries then manifest with atomic renames, prunes old builds, checks the live manifest).
Friend bundles get the matching `update.json` from `scripts/package-friends.sh` when
`~/.config/poz2/update-token` exists (or `--update-token-file`).

## Statistics

The site counts, `poz2-server` counts ([its README](../poz2-net/README.md)), and one report
(`src/stats.rs`) puts both together:

* **Downloads** from `/download/{windows,linux}` by release and platform. A download counts when its
  last byte has gone out; `HEAD` and broken-off ones do not. The game's own updates come from here
  too and are in the number. Friend bundles use `/api/update/*`, which counts nothing.
* **Update checks**: requests for `/download/manifest.json`. Those whose `User-Agent` starts with
  `poz2-client/` also by version and, if the client names one, system.
* **GitHub's download counts** of the client builds in the latest 20 releases, asked for once an hour
  with the same client and token as the issues. A failure keeps the last known counts. Tests never ask.
* **Players, versions, peaks and matches** from the server's `server_metrics.json` in `--ladder-dir`.
  When the server has not written for five minutes it counts as down, and nobody as online.

The site's part is `<data-dir>/web_metrics.json` (`poz2.web-metrics.v1`, mode 0600, replaced in one
step at most every ten seconds and at a normal stop): 90 days, and totals since the first. It holds
numbers only. No address and no `User-Agent` is stored. A damaged file is renamed to
`web_metrics.json.damaged` and the counts start over. A cache in front of the site answers some
requests itself (`max-age` 300 and 60 seconds), and those are not counted.

`GET /api/admin/stats` answers JSON and `GET /admin/stats` the same as a page. Both want the update
token, as `X-POZ2-Update-Token` or as `Authorization: Bearer`; without it, without
`--update-token-file`, or with another method they answer the 404 of an unknown path. Friend bundles
hold the same token, so whoever has one can read these numbers. `poz2-web stats` prints the same
JSON on the server, and `scripts/poz2-stats` makes a summary of it over SSH.

## Build and test

```sh
cargo test -p poz2-web
cargo build --release --target x86_64-unknown-linux-musl --bin poz2-web
cp target/x86_64-unknown-linux-musl/release/poz2-web dist/poz2-web-linux-musl
```

## Deploy

Run it beside `poz2-server` as the same `poz2` user using `deploy/poz2-web.service`:

```sh
scp dist/poz2-web-linux-musl root@<server>:/root/poz2-web.new
ssh root@<server> 'install -m 0755 /root/poz2-web.new /usr/local/bin/poz2-web &&
  install -d -m 0750 -o poz2 -g poz2 /var/lib/poz2/bugs &&
  systemctl restart poz2-web'
```

Put a reverse proxy (HTTPS on 443 with a ~22 MiB upload cap on `POST /api/reports`) in
front of port 8080. The unit lets the site write to `/var/lib/poz2`, not only to its `bugs`
folder: linking replaces `identities.json` there. A restart re-derives the next report ID from the folders on disk.
