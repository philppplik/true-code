# 0014 — Releases, one-line install and verified self-update

Status: accepted · 2026-12-31 · supersedes the "no installer yet" note in docs/INSTALL.md

## Context

Until 0.2.0, installing true-code meant cloning the repository and running
`cargo install --path crates/tc-cli`. That is fine for a developer with a Rust
toolchain and a dead end for everyone else. Updating meant `git pull`, and
`truecode update` could only compare a commit hash against `main` and print
instructions.

The roadmap (P5) asked for prebuilt binaries and installers, and SECURITY.md
promises that nothing replaces the installed binary without verification.

## Decision

**Releases are raw, per-platform binaries.** A tag `v*` triggers
`.github/workflows/release.yml`, which builds `truecode` on Windows x64/ARM64,
Linux x64/ARM64 and macOS arm64/x64 on GitHub-hosted runners, attests each file
with build provenance, and publishes the files plus `SHA256SUMS.txt`.

Raw binaries instead of archives: the installer and `truecode update` then share
one trivial extraction step (none), and on Unix the file keeps its mode. The name
is the contract: `truecode-<os>-<arch>[.exe]`.

**Installers verify before they install.** `scripts/install.ps1` and
`scripts/install.sh` download the release asset and `SHA256SUMS.txt`, compare
the hash and refuse on a mismatch. On Windows the binary goes to
`%LOCALAPPDATA%\Programs\true-code` and the user `PATH`; on Unix to
`~/.local/bin` with a `true-code` symlink. Neither script needs administrator
rights.

**`truecode update` checks; `truecode update --yes` installs.** The check asks
the GitHub releases API and compares semantic versions. Installing downloads the
platform binary, verifies its SHA-256 against the release's checksum list, writes
the verified file beside the running binary as `.new`, moves the running binary
to `.old` (on Windows a running `.exe` can be renamed but not overwritten), and
moves the new file into place. If the final rename fails, the old binary is put
back. A checksum mismatch deletes the download and aborts before anything is
touched.

The SHA-256 implementation lives in `tc-cli/src/sha256.rs` with the published
FIPS test vectors; no extra crate is pulled in for one hash function.

**Nothing installs or updates in the background.** No daemon, no startup check.
The TUI's About screen shows the version and the two commands; it does not
install anything.

## Consequences

Good: `irm … | iex` and `curl … | sh` are the whole install. A user on an older
release can update with one command and verify what they got. Windows users
never need a C toolchain, because TLS is the native stack and releases need no
extra runtime.

Bad: the install scripts and the update check depend on GitHub Releases being
reachable. A corporate proxy that blocks GitHub needs a manual download, which
still works because every asset is a plain binary with a published checksum.

Also bad: `truecode update --yes` does not verify the build provenance
attestation itself (it checks SHA-256 only); `gh attestation verify` remains the
way to check where a file was built. The previous binary is kept as `.old`
until the next update; nothing deletes it automatically.

Not covered: no `winget`, `scoop`, `brew` or crates.io publication yet, and no
code signing certificate, so Windows SmartScreen may warn on first run.
