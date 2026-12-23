# Releasing and updates

## Version rule

- A version changes **only after the owner confirms it**. Until then, builds and installs keep
  the current version.
- A bump is always `+0.0.1` (for example `0.1.0` → `0.1.1`). Anything larger happens only when
  the owner names the version.
- A released version is never released again or overwritten; the next release needs a bump.
- Ask before bumping. An agent asks the owner in chat; the script asks in the terminal.

The version lives in `package.json`, `package-lock.json`, `Cargo.toml` (workspace), `Cargo.lock`
and `src-tauri/tauri.conf.json`. `scripts/release.mjs` changes all of them; the app reads its
version from the build.

## Changelog

Every user-visible change adds a line under `## [Unreleased]` in [`CHANGELOG.md`](../CHANGELOG.md),
in `Added`, `Changed`, `Fixed` or `Removed`. A release turns that section into the version's
section, and it becomes the release notes and the update prompt's text.

## Release

Releasing needs the owner's explicit request. From a clean `main`:

`node scripts/release.mjs` (options: `--bump`, `--keep`, `--local`)

It asks about the version, dates the changelog, runs `npm run verify:prebuild`, asks again,
then commits, tags `vX.Y.Z` and pushes.

- **Without `--local`** the tag starts [the release workflow](../.github/workflows/build.yml),
  which builds Apple silicon, Intel and Windows installers and publishes them.
- **With `--local`** this Mac builds and publishes its own architecture only, for when GitHub
  Actions is unavailable.

Then install on this Mac with `bash scripts/install-macos.sh` (after `--local`) or from the
release download.

## Signing keys

**Update signing key** (required). Create it once with the Tauri signer, stored at
`~/.tauri/inputinsync-updater.key`; put the public half in `plugins.updater.pubkey` in
`src-tauri/tauri.conf.json`. Back up the private key: if it is lost, installed apps can never
update again. Never commit or log it.

**macOS certificate.** Sign every release with the same certificate, or macOS may ask for the
permissions again after an update. For `--local`, name it once per clone with
`git config inputinsync.signingIdentity "<certificate name>"` (or set `APPLE_SIGNING_IDENTITY`).

**Workflow secrets:** `TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, and
optionally `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`. The
owner adds them.

## How updates reach users

The app reads `latest.json` from the newest release of the repository named in
`plugins.updater.endpoints`. That repository must be **public**; while it is private, checks
fail quietly. Behaviour is in `src-tauri/src/update.rs`:

- Checks 20 seconds after launch and every 6 hours (**Check for updates**, default on), and from
  the menu or Settings.
- With **Install automatically** (default on) it downloads and verifies in the background.
- macOS installs in place while no keyboard or mouse is being shared, then offers a restart.
  Windows installs when the user presses **Restart now**, because its installer closes the app.

## Public repository

This repository is public. Commit with a GitHub no-reply email, use sample data in tests and
screenshots, and never commit keys, real addresses or device names.
