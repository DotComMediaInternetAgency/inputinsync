# Releasing and updates

## Version rule

- A version changes **only after the owner confirms it**. Until then, builds and installs keep
  the current version.
- A bump is always `+0.0.1` (for example `0.1.0` → `0.1.1`). Anything larger happens only when
  the owner names the version.
- A released version is rebuilt and its current computer's assets are overwritten by default
  when no bump is requested. Use `--bump` only when the owner approves the next version.
- Ask before bumping. An agent asks the owner in chat; the script asks in the terminal.

The version lives in `package.json`, `package-lock.json`, `Cargo.toml` (workspace), `Cargo.lock`
and `src-tauri/tauri.conf.json`. `scripts/release.mjs` changes all of them; the app reads its
version from the build.

## Changelog

Every user-visible change adds a line under `## [Unreleased]` in [`CHANGELOG.md`](../CHANGELOG.md),
in `Added`, `Changed`, `Fixed` or `Removed`. A release turns that section into the version's
section, and it becomes the release notes and the update prompt's text.

## Release

**Never run CI on GitHub.** Verification, builds and releases happen only on the owner's own
computers. Do not add workflows under `.github/workflows/`.

Releasing needs the owner's explicit request. From a clean `main`:

`node scripts/release.mjs` (options: `--bump`, `--keep`)

It asks about the version, dates the changelog, runs `npm run verify:prebuild`, asks again,
commits, tags `vX.Y.Z`, pushes, builds this computer's installer and publishes it with the
update feed. It builds from a copy in a shared folder (`/Users/Shared/inputinsync-build` or
`C:\\Users\\Public\\inputinsync-build`) so that the app does not record a personal folder name.

The release build turns off any compiler cache (`RUSTC_WRAPPER`): a cache can return an app with an
old update key or interface built in. The script also refuses to publish a build without the current
key.

**Both platforms.** The owner may release from either macOS or Windows. Release on one computer,
then pull the resulting `main` and tag on the other and run the same script: it rebuilds that
computer's installer and replaces its asset and the shared update feed in the same release. The second
computer needs the same update signing key and `gh` signed in. The private key and shared
passphrase are maintained in the owner's pCloud Tauri key inventory under
`P:\#DCM-DEVELOPMENT\02-SYNC-DATA\TAURI-KEYS` (and `~/pCloud Drive/#DCM-DEVELOPMENT/02-SYNC-DATA/TAURI-KEYS` on macOS); the app-specific key is in its `InputInSync`
subfolder. Configure `TAURI_SIGNING_PRIVATE_KEY` to that `updater.key` path and configure the
clone-local `inputinsync.signingPassphraseFile` Git setting to the protected
`SIGNING-PASSPHRASE.txt` path. Never copy either secret into this repository.

When asked to build, install and release on Windows, use the current version unless the owner
explicitly approves a bump. Run `node scripts/release.mjs --keep` to rebuild and overwrite the
current release assets without prompting. If macOS has already published that version, running the
script on Windows replaces the Windows installer and update feed in the existing release. Then install with
`powershell -ExecutionPolicy Bypass -File scripts/install-windows.ps1` and the installer path
shown by the release build. The install script verifies and launches the installed app.

Then install on macOS with
`bash scripts/install-macos.sh /Users/Shared/inputinsync-build/target/release/bundle/macos/InputInSync.app`.

## Signing keys

**Update signing key** (required). Create it once with the Tauri signer, stored at
`~/.tauri/inputinsync-updater.key`; put the public half in `plugins.updater.pubkey` in
`src-tauri/tauri.conf.json`. Back up the private key: if it is lost, installed apps can never
update again. Never commit, upload or log it.

The key is protected by a passphrase. Never put the passphrase in the repository, a command line,
a log or a chat. The release script takes it from `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, or reads
it from a private file named once per clone with
`git config inputinsync.signingPassphraseFile "<path>"`.

The backup copy lives in the owner's private key vault (cloud storage, outside this repository),
in this app's own folder as `updater.key` and `updater.key.pub`. To set up another computer, copy
`updater.key` to `~/.tauri/inputinsync-updater.key`. After creating or replacing a key, update the
vault before releasing. Do not write the vault's path into this public repository.

**macOS certificate.** Sign every release with the same certificate, or macOS may ask for the
permissions again after an update. Name it once per clone with
`git config inputinsync.signingIdentity "<certificate name>"` (or set `APPLE_SIGNING_IDENTITY`).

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
