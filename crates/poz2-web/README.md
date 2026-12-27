# poz2-web: the POZ2 website

`poz2-web` is one static binary (musl) that serves the project homepage and
the bug-report form at the address you host it on, shows the ladder of the `poz2-server` beside it,
lets players link their key to a Steam account, and doubles as the triage CLI agents run on the server. No login: an open form with rate limits, a honeypot field and strict upload
checks.

## What it serves

| Route | What |
| --- | --- |
| `GET /` | the project homepage (`src/assets/home.html`, `app.css`; everything is embedded in the binary, no CDN). With `build`, `map`, `army` or `report` in the query it answers 303 to `/bugs` with the same query: the game's Report Bug button opens `/?build=...` |
| `GET /bugs` | the bug-report form and the board (`index.html`, `app.js`) |
| `POST /api/reports` | new report, `multipart/form-data` |
| `GET /api/reports[?status=new]` | reports, newest first, as JSON |
| `GET /api/reports/{id}` | one report |
| `GET /attachments/{id}/{file}` | an attachment: `nosniff`, `CSP: default-src 'none'; sandbox`, images `inline`, logs and replays `attachment` |
| `GET /ladder` | the leaderboards and recent matches (`ladder.html`, `ladder.js`, embedded as well) |
| `GET /api/ladder` | one leaderboard, as JSON |
| `GET /api/ladder/player?name=...` | one player's ratings and last matches, as JSON |
| `GET /api/matches` | recent matches, as JSON |
| `GET /link[?pubkey=...&name=...&ts=...&sig=...]` | where a player links a key to a Steam account (`link.html`) |
| `GET /auth/steam?pubkey=...[&name=...&ts=...&sig=...]`, also as `/link/start` | 303 to Steam's sign-in page |
| `GET /auth/steam/callback` | where Steam sends the player back to; links the key and confirms it |
| `GET /api/identity/status?pubkey=...` | what is known about a key, as JSON |
| `GET /healthz` | `{"ok":true,"service":"poz2-web"}` |

There is no HTTP endpoint that changes or deletes a report. Triage happens only through the
CLI on the host.

The navigation bar and the footer are written once, in `src/http.rs`, and take the place of
`<!--nav-->` and `<!--footer-->` in each page. With client releases on, the homepage also
shows the version `manifest.json` names; without one the badge is left out.

The pages keep CSS and JS in separate embedded files so its Content-Security-Policy can be
`script-src 'self'` with nothing inline. Every user string reaches the page through
`textContent`. A new tab on the bug desk needs one `<button class="tab" data-tab="x">` and
one `<section id="tab-x">`.

## Ladder

`/ladder` and its three endpoints show what `poz2-server` keeps in its data folder:
`ladder.json` and `match_history.json`. They only read. `serve --ladder-dir` names that folder
(default `/var/lib/poz2`); with an empty value (`--ladder-dir ""`) the four routes answer 404
like any unknown path.

| Endpoint | Parameters, all optional unless marked | Answer |
| --- | --- | --- |
| `GET /api/ladder` | `mode` (`1v1`, `2v2`, `3v3`, `4v4`; default `1v1`), `faction` (`soviet`, `german`, `aef`, `west_german`, `british`; default: all armies in one board), `search` (part of a name), `limit` (default and most 100) | `{"mode", "faction", "rows", "newcomers"}` |
| `GET /api/ladder/player` | `name` (required), `limit` (matches; default 20, most 50) | `{"player", "ratings", "matches", "coh2_boards", "coh2_recent_matches"}` |
| `GET /api/matches` | `mode`, `name` (a player), `limit` (default 20, most 50) | `{"matches"}`, newest first |

Beside the rating itself, each row of `rows` and `ratings` has:

| Field | What |
| --- | --- |
| `verified` | the name belongs to a player with a linked Steam account (compared without case and spacing) |
| `country_code` | two letters or `null` |
| `global_elo` | the player's Elo over all armies and queues, weighted by games played |
| `coh2_imported_rank` | rank 1 to 20 on CoH2's own ladder or `null`; verified players only |

`newcomers` lists the linked players no board shows yet, because they have not finished an
automatch here (highest CoH2 rank first; `search` and `limit` apply, `mode` and `faction` do
not). `player` is the linked player of that name or `null`. Both have `name`, `verified`,
`country_code` and `coh2_imported_rank`.

`coh2_boards` and `coh2_recent_matches` are what a linked player brought along from CoH2, as
they stand in `identities.json` (see below); empty for everybody else. `/ladder` shows the
boards as a table and puts the matches among the POZ2 ones, each tagged with its game.

All of this comes from `identities.json` in the same folder, read again when it changes. If it
is missing or damaged, the boards show without it.

An unknown mode or army, or a missing `name`, answers 400. Too many requests from one address
answer 429.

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
  CoH2 record to the new key and sets `revoked` on the old one.
- **Names.** A name another active key holds is refused; the player gets the Steam name, else
  `Player <id>`, and is told so. Linking the same key again with another name renames it.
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
"display_name", "steam_linked", "steam_name", "coh2_imported_rank", "coh2_imported_elo"}`, never
the Steam ID. A replaced key has `"revoked": true` and nothing else about its owner. A `pubkey`
that is not 64 lower-case hex digits answers 400. It shares the ladder's rate limit.

HTTPS to Steam and Relic needs a CPU with AES and AVX2 (virtual machines: CPU type `host`);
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
poz2-web serve  --bind 0.0.0.0:8080 --data-dir /var/lib/poz2/bugs [--ladder-dir /var/lib/poz2] [--public-url https://poz2.org]
poz2-web list   [--status new] [--json]
poz2-web show   RPT-0001
poz2-web update RPT-0001 [--status fixed] [--bug-id BUG-179] [--fixed-in <sha>] [--note "..."]
poz2-web delete RPT-0001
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
