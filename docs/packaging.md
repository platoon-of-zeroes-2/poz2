# Packaging a release

How to turn a checkout into the files players download. Nothing here ever packs a Company of
Heroes 2 file: each script has a list of the files a bundle may hold and stops at any other,
and at any game-data extension.

| Script | Result in `dist/` | For |
| --- | --- | --- |
| `scripts/package-linux.sh` | `poz2-<version>-linux-x86_64.tar.gz` | everyone on Linux |
| `scripts/package-windows.sh` | `poz2-<version>-windows-x86_64.zip` | everyone on Windows |
| `scripts/package-friends.sh` | `PlatoonOfZeroes2-*` | a group with its own server: takes a server address and an update token |

The version is the one in `Cargo.toml`. `dist/` is ignored by git. All three print their
options with `--help`.

## Linux

```sh
scripts/package-linux.sh --dry-run    # assemble, check and list; builds and packs nothing
scripts/package-linux.sh              # build and write the archive
```

The archive holds `poz2-client`, `poz2`, `platoon-of-zeroes-2.desktop`, an icon drawn for this
project (`platoon-of-zeroes-2.svg`), `install.sh`, `README-LINUX.txt`, `LICENSE` and
`OFL-Barlow.txt`, the license of the fonts in the menus. All but the binaries and the licenses
are written by the script itself; edit them there.

`install.sh` needs no root. It copies the programs to `~/.local/share/platoon-of-zeroes-2`,
links them into `~/.local/bin` and adds the menu entry in `~/.local/share/applications`. The
programs have a folder of their own because the game writes `coh2_path.txt` and its updates
beside itself. Running it again updates the install. It has no uninstall option;
`README-LINUX.txt` lists what to delete.

To try it without touching your own account:

```sh
mkdir -p /tmp/poz2-home
HOME=/tmp/poz2-home XDG_DATA_HOME= dist/poz2-<version>-linux-x86_64/install.sh
```

A binary runs on systems with the glibc of the build machine or a newer one. Release builds
are therefore made in Ubuntu 22.04 (`.github/workflows/release.yml`). The same binaries give
the same archive: owner, order and dates in it are fixed.

## Windows

On Linux this needs [cargo-xwin](https://github.com/rust-cross/cargo-xwin) and
`rustup target add x86_64-pc-windows-msvc`. On Windows run it in Git Bash.

```sh
scripts/package-windows.sh --dry-run
scripts/package-windows.sh
```

The zip holds `poz2-client.exe`, `poz2.exe`, `Create-Desktop-Shortcut.ps1` (desktop and Start
menu shortcuts), `poz2.iss`, `README-WINDOWS.txt`, `LICENSE.txt` and
`OFL-Barlow.txt`.

### The one-click installer

`packaging/windows/poz2.iss` is an [Inno Setup](https://jrsoftware.org/isinfo.php) script,
version 6.3 or newer. The copy in the zip has the version filled in, so on Windows:

```bat
cd poz2-<version>-windows-x86_64
iscc poz2.iss
```

writes `poz2-<version>-windows-x86_64-setup.exe` beside that folder. It installs for the
current user without administrator rights and comes with an uninstaller. Keep its `AppId`:
Windows recognises an update by it.

## Ready-made binaries

Both scripts take binaries built elsewhere, for example by the release workflow:

```sh
scripts/package-linux.sh --bin-dir path/to/binaries
scripts/package-windows.sh --bin-dir path/to/binaries
```

The folder must hold both programs. The workflow's Windows job does not build `poz2.exe` yet.

## Before you publish

1. `scripts/public-hygiene-check.sh` passes.
2. No script printed `holds paths of your home folder`. The Linux script builds with
   `--remap-path-prefix`, which keeps them out. For Windows use the binaries of the release
   workflow, or set `RUSTFLAGS` as it does.
3. Unpack the archive on a clean machine or in a fresh account and start a match.
4. The tag `v<version>` is public. The license asks for the source of every binary handed out,
   and both README files point at that tag.

## Trying the features the README files mention

```sh
poz2 map-check some_map.sga      # exit status 1 when the map is broken
poz2 pack-assets --dry-run ~/poz2-assets
```

Community maps are looked for in `~/.config/poz2/maps` (`%APPDATA%\poz2\maps` on Windows, or
the folder in `POZ2_MAPS_DIR`), in the game's own `mods/scenarios` folders and in Steam's
Workshop folder. A map is offered in the lobby when nothing in it is broken, it adds nothing
but a map, and it lies in a `community` folder inside its archive, as Workshop maps usually
do.
