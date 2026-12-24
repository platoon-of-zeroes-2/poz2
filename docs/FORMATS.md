# Essence Engine 3.0 (CoH2) Binary Formats

Documented from clean-room inspection of local *Company of Heroes 2* archives and community modding specifications.

## 1. SGA v7 Archive (`*.sga`)

All 41 base archives in `CoH2/Archives/` use SGA Version 7.

### Header (`0x00..0x98`, 152 bytes)

| Offset | Type | Field |
| --- | --- | --- |
| `0x00` | `[u8; 8]` | Magic: `"_ARCHIVE"` |
| `0x08` | `u32` | Version: `7` |
| `0x0C` | `[u16; 64]` | UTF-16LE archive display name (null-padded) |
| `0x8C` | `u32` | `toc_size` — length of the TOC buffer starting at `0x98` |
| `0x90` | `u32` | `data_offset` — file byte offset where the data section begins |
| `0x94` | `u32` | `reserved` (`1`) |

### TOC Header (first 40 bytes of TOC buffer at `0x98`)

All offsets below are relative to the start of the TOC buffer (`0x98`).

| Offset | Type | Field |
| --- | --- | --- |
| `0x00` | `u32` | `toc_entries_offset` |
| `0x04` | `u32` | `toc_entries_count` |
| `0x08` | `u32` | `folders_offset` |
| `0x0C` | `u32` | `folders_count` |
| `0x10` | `u32` | `files_offset` |
| `0x14` | `u32` | `files_count` |
| `0x18` | `u32` | `strings_offset` |
| `0x1C` | `u32` | `strings_count` |
| `0x20` | `u32` | `hash_table_offset` (SHA-1 block verification table) |
| `0x24` | `u32` | `block_size` (typically `262144` = 256 KiB) |

### TOC Entry (148 bytes each)

- `alias`: `[u8; 64]` (null-terminated ASCII, e.g. `"attrib"`, `"data"`)
- `name`: `[u8; 64]` (null-terminated ASCII, e.g. `"attribdata"`)
- `folder_start`, `folder_end`, `file_start`, `file_end`, `root_folder`: 5 × `u32`

### Folder Entry (20 bytes each)

- `name_offset`, `sub_folder_start`, `sub_folder_end`, `file_start`, `file_end`: 5 × `u32`
- `name_offset` points to a null-terminated UTF-8/ASCII relative path in the string table (using `\` separators).

### File Entry (30 bytes each)

| Offset | Type | Field |
| --- | --- | --- |
| `0x00` | `u32` | `name_offset` (into string table; filename only) |
| `0x04` | `u32` | `data_offset` (relative to archive's `data_offset`) |
| `0x08` | `u32` | `compressed_len` |
| `0x0C` | `u32` | `uncompressed_len` |
| `0x10` | `u32` | `mtime` (Unix timestamp) |
| `0x14` | `u8` | `verification_type` (`0`, `1`, `2`, `4`) |
| `0x15` | `u8` | `storage_type` (`0` = stored, `1` = zlib stream, `2` = zlib buffer) |
| `0x16` | `u32` | `crc32` (CRC32 of the stored/compressed payload bytes) |
| `0x1A` | `u32` | `hash_offset` (byte offset into SHA-1 block hash table) |

## 2. Relic Chunky v3 (`*.rgd`, `*.sgb`, `*.rgm`, `*.rgt`, ...)

### File Header (36 bytes)

- `0x00..0x10`: `"Relic Chunky\r\n\x1a\0"`
- `0x10`: `version: u32` (`3`)
- `0x14`: `platform: u32` (`1`)
- `0x18`: `header_size: u32` (`36`)
- `0x1C`: `chunk_header_size: u32` (`28`)
- `0x20`: `min_version: u32` (`1`)

### Chunk Header (28 bytes + `name_len`)

- `kind: [u8; 4]` — `"FOLD"` (container of child chunks) or `"DATA"` (leaf payload)
- `id: [u8; 4]` — 4-character chunk identifier (e.g. `"AEGD"`, `"SCEN"`, `"TERR"`, `"HFLD"`)
- `version: u32`
- `data_size: u32`
- `name_len: u32`
- `unk1: i32` (`-1`), `unk2: u32` (`0`)
- `name: [u8; name_len]` (UTF-8/ASCII, optional trailing NUL)

## 3. RGD Attribute Tree (`DATA:AEGD`)

- `crc32: u32` — standard IEEE CRC32 of the payload immediately following `payload_len`
- `payload_len: u32`
- Root table begins at offset `8`:
  - `entry_count: u32`
  - `entry_count` entries of `(key_hash: u32, value_type: u32, value_offset: u32)` (12 bytes each)
  - `value_offset` is relative to the byte immediately after the entry array (`table_start + 4 + entry_count * 12`).
- Key hash algorithm: **Bob Jenkins `lookup2`** (`initval = 0`) over ASCII/UTF-8 lowercase field name bytes.
- Value types:
  - `0`: `f32` (LE)
  - `1`: `i32` / `u32` (LE)
  - `2`: `bool` (`u8 != 0`)
  - `3`: NUL-terminated ASCII/UTF-8 string
  - `4`: NUL-terminated UTF-16LE string (commonly localization keys like `$11056102` or `$abb3...`)
  - `100`: Nested key-value `Table`
  - `101`: Nested list/array `Table` (same binary layout as `100`)

## 4. Scenario Binary (`*.sgb`) + Metadata (`*.info`)

- `*.info` is a plain Lua table defining `HeaderInfo`: `scenarioname`, `maxplayers`, `mapsize = {w, h}`, and `point_positions` (victory points, starting positions, strategic/fuel/munition points).
- `*.sgb` is a Relic Chunky v3 tree:
  - `FOLD:SCEN / FOLD:GEWD / FOLD:TERR / DATA:INFO`: terrain vertex dimensions (`width_verts`, `height_verts`), cell size (`1.0 m`), playable size (`384 x 384 m`, etc.), terrain chunk grid (`18 x 18`).
  - `FOLD:SCEN / FOLD:GEWD / FOLD:TERR / FOLD:HITE / DATA:HFLD`: `u32 width`, `u32 height`, followed by `width * height` `f32` base elevation samples (plus auxiliary per-vertex terrain/snow/ice layers).
  - `FOLD:SCEN / FOLD:MEAD / FOLD:IMPE / DATA:imps`: `u32 width`, `u32 height`, followed by `width * height` `u8` impassability bitmasks over the playable map area (`0x00` = passable, non-zero e.g. `0x3f` = blocked across all 6 movement classes).
