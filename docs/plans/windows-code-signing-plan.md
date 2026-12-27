# Plan: Windows Trust, Packaging & SignPath Foundation Code Signing

## Problem

Unsigned, cross-compiled single-file Rust executables that include an HTTPS self-updater routinely trigger two Windows warnings for casual players:

1. **Windows Defender SmartScreen** ("Windows protected your PC") on every new release because the `.exe` has no Authenticode signature.
2. **Windows Security / Defender ML false positives** (e.g., `Win32/Wacatac`) because the binary lacks Windows `VERSIONINFO` / `.ico` resources, is cross-compiled via `cargo-xwin`, and embeds self-download / self-replace logic.

Requiring average players to add Defender folder exclusions hurts adoption.

---

## Phase 1 — Immediate Engineering Fixes (`v0.94.0`, $0)

### 1. Embed Windows Icon & `VERSIONINFO` Metadata
- Add `winresource` as a `[target.'cfg(windows)'.build-dependencies]` in `crates/poz2-render/Cargo.toml` and `crates/poz2-cli/Cargo.toml`.
- Generate a crisp multi-resolution `assets/poz2.ico` (16, 32, 48, 64, 128, 256 px) from the POZ2 emblem art (zero Relic assets).
- In `crates/poz2-render/build.rs` (when `CARGO_CFG_TARGET_OS == "windows"`):
  - Set `.set_icon("...")`
  - Set `ProductName = "Platoon of Zeroes 2"`
  - Set `FileDescription = "Platoon of Zeroes 2 — Open-Source RTS Client"`
  - Set `OriginalFilename = "poz2-client.exe"`
  - Set `LegalCopyright = "GPL-3.0-or-later"`
  - Set `FileVersion` / `ProductVersion` from `CARGO_PKG_VERSION`.
- Verify `cargo xwin check` / native `windows-latest` build cleanly embeds the resource table.

### 2. Native GitHub Actions MSVC Release Builds + Clean Packaging
- Update `.github/workflows/release.yml` so official Windows binaries are compiled natively on **`windows-latest`** with standard MSVC (passing `POZ2_RELEASE_PUBKEY`, `POZ2_DEFAULT_SERVER`, and `POZ2_WEB_ORIGIN` from repo Actions variables/secrets — never hardcoded in git).
- Package Windows releases cleanly as:
  - A **Windows installer** (Inno Setup or WiX `.msi`) that installs to `%LocalAppData%\Programs\Platoon of Zeroes 2\` (no admin UAC needed) + creates Start Menu & Desktop shortcuts, AND
  - A portable **`.zip`** (`poz2-vX.Y.Z-windows-x64.zip`) containing `poz2-client.exe`, `README.txt`, and `LICENSE`.
- Mirror the native CI-built Windows artifact into `poz2.org/download/windows` (keeping Ed25519 `manifest.json.sig` verification intact).

### 3. Microsoft Security Intelligence (WDSI) Submission Until Signed
- For any unsigned beta release that triggers Defender ML detection, submit the exact release `.exe` to `https://www.microsoft.com/en-us/wdsi/filesubmission` (*Home user → Incorrectly detected as malware*). Usually clears within a few hours across Windows Defender definitions.

---

## Phase 2 — Free Open-Source Authenticode Signing via SignPath Foundation ($0)

**[SignPath Foundation](https://signpath.org/)** provides free, trusted Authenticode code signing for qualifying open-source projects, with certificates issued to **SignPath Foundation** (protecting maintainer privacy while giving full SmartScreen / Defender trust).

### Eligibility & Prerequisites Checklist
- [x] OSI-approved open-source license (`GPL-3.0-or-later`)
- [x] Public GitHub repository (`platoon-of-zeroes-2/poz2`)
- [x] Automated GitHub Actions release workflow (`.github/workflows/release.yml`)
- [ ] Add a **Code Signing Policy** section to `README.md` (SignPath requires a brief statement noting *"Free code signing provided by SignPath.io, certificate by SignPath Foundation"*, linking to SignPath's privacy/signing terms and naming the project team/approvers).
- [ ] Ensure the Windows build job in `.github/workflows/release.yml` produces deterministic/auditable build artifacts directly on GitHub-hosted runners (`windows-latest`), uploaded as a workflow artifact before signing.
- [ ] Submit the SignPath Foundation application for `platoon-of-zeroes-2/poz2`.
- [ ] Once approved: add `signpath/github-action-submit-signing-request` to `.github/workflows/release.yml` so tagged releases automatically sign `poz2-client.exe` and the Windows installer, attach them to GitHub Releases, and publish them to `poz2.org`.

---

## Verification Criteria
1. `poz2-client.exe` displays the POZ2 icon and full Details tab (`Product name`, `File version`, `Copyright`) in Windows Explorer Properties.
2. Fresh download of the signed Windows build/installer on a clean Windows 11 VM launches with **zero** SmartScreen warnings and **zero** Windows Defender blocks.
3. Auto-updater continues verifying Ed25519 signatures (`manifest.json.sig`) independently of Windows Authenticode.
