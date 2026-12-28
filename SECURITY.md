# Security Policy

## Supported Versions

Security fixes are applied to the latest published release on `main` (auto-updates are served via `https://poz2.org`).

| Version | Supported |
| --- | --- |
| Latest release (`v0.95.x` / `v0.96.x`) | Yes |
| Older releases | No — please update |

## Release Verification

- Official client updates distributed from `https://poz2.org` and GitHub Releases are verified with **Ed25519** signatures against the release public key baked into the client (`manifest.json.sig`).
- Release archives include `SHA256SUMS` for independent checksum verification.
- POZ2 never ships or commits copyrighted *Company of Heroes 2* game files, private keys, or user credentials.

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities (network protocol crashes, remote code execution, auth bypasses, signature verification issues, or website/API vulnerabilities).

Instead, report vulnerabilities privately using either:
1. **GitHub Private Vulnerability Reporting** under the **Security → Advisories** tab on this repository (preferred), or
2. **Email:** `contact@poz2.org`

Please include steps to reproduce, the affected version/commit, and any relevant logs or crash traces. We aim to acknowledge reports within 48 hours and coordinate a fix before public disclosure.
