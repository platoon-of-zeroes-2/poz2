# poz2-web: the POZ2 bug-report website

`poz2-web` is one static binary (about 3.4 MB, musl) that serves the bug-report site
friends use at the address you host it on, and doubles as the triage CLI agents run on
the server. No login: an open form with rate limits, a honeypot field and strict upload
checks.

## What it serves

| Route | What |
| --- | --- |
| `GET /` | the page (`src/assets/index.html`, `app.css`, `app.js`, all embedded in the binary; no CDN) |
| `POST /api/reports` | new report, `multipart/form-data` |
| `GET /api/reports[?status=new]` | reports, newest first, as JSON |
| `GET /api/reports/{id}` | one report |
| `GET /attachments/{id}/{file}` | an attachment: `nosniff`, `CSP: default-src 'none'; sandbox`, images `inline`, logs and replays `attachment` |
| `GET /healthz` | `{"ok":true,"service":"poz2-web"}` |

There is no HTTP endpoint that changes or deletes a report. Triage happens only through the
CLI on the host.

The page keeps CSS and JS in separate embedded files so its Content-Security-Policy can be
`script-src 'self'` with nothing inline. Every user string reaches the page through
`textContent`. New tabs (Downloads, Info) need one `<button class="tab" data-tab="x">` and
one `<section id="tab-x">`.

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
poz2-web serve  --bind 0.0.0.0:8080 --data-dir /var/lib/poz2/bugs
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
turns on two endpoints for the game's launch auto-updater
(`crates/poz2-render/src/updater.rs`):

| Endpoint | Answer |
| --- | --- |
| `GET /api/update/manifest` | `<releases-dir>/manifest.json`, `application/json`, `no-store` |
| `GET /api/update/download/{windows,linux}` | the file the manifest names for that platform, streamed, exact `Content-Length`, `nosniff`, `no-store` |

Both require the header `X-POZ2-Update-Token` to equal the token file's contents
(trimmed, compared in constant time). Without both flags, or with a missing or wrong
header, an unknown platform, another method or a missing file, they answer the same 404
as any unknown path, so a scanner cannot tell they exist. The public page never links to
them. A missing token file only switches the feature off (logged, token never printed);
the bug site keeps running. Manifest file names must be plain base names
(`[A-Za-z0-9._-]`, no `..`, no leading dot) and regular files (no symlinks).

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
front of port 8080. A restart re-derives the next report ID from the folders on disk.
