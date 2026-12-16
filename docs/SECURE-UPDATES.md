# Secure in-app updates

Controller Hub uses the official Tauri v2 updater plugin and GitHub Releases as its update host.

## Intended update flow

1. The installed app checks the stable GitHub Releases feed.
2. The user sees the new version and release notes inside Controller Hub.
3. On confirmation, Tauri downloads and verifies the signed Windows update bundle.
4. The Windows installer applies the update and the app relaunches.
5. Profiles and settings stay in the per-user app config directory; the updater does not replace that data.

## Signing is mandatory

Tauri updater signatures are not disabled. The repository must contain only the public key. The private key and its optional password must be stored as GitHub Actions secrets:

- `TAURI_SIGNING_PRIVATE_KEY`
- `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`

Never commit the private key, include it in the app, or paste it into source files.

## One-time release-key setup

After the first successful development build, generate the signing pair from the project directory:

```powershell
npm.cmd run tauri signer generate -- -w "$env:USERPROFILE\.tauri\controller-hub.key"
```

The Tauri CLI writes a private key and a corresponding `.pub` public-key file. Keep a secure offline backup of the private key. Add the private-key file contents and the password (if set) to the repository's Actions secrets. The public-key file contents are safe to publish and must be placed in `src-tauri/tauri.release.conf.json` as `plugins.updater.pubkey`. The release-only overlay enables updater artifacts; ordinary development builds remain unsigned and do not call the updater.

Only after the public key and GitHub secrets are configured should signed updater artifacts and release publishing be enabled. Existing signed installations are tied to this key; losing it prevents future updates.

## GitHub setup

1. Generate a permanent key pair once with the Tauri CLI command above. Keep the private key in a safe offline backup.
2. Add the private key contents as the repository Actions secret `TAURI_SIGNING_PRIVATE_KEY`. If you protected the key with a password, also add `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Never add the private key to the repository.
3. Copy the contents of the public `.pub` file into `src-tauri/tauri.release.conf.json`, replacing `REPLACE_WITH_TAURI_PUBLIC_KEY`.
4. Before tagging, set the same new SemVer version in `package.json`, `src-tauri/Cargo.toml` and `src-tauri/tauri.conf.json` (for example `0.1.3`). The release workflow checks that the `v`-prefixed tag matches all three values.
5. Push the matching version tag (for example `v0.1.3`). The release workflow builds a signed Windows installer and a signed updater bundle, and creates a draft GitHub Release with `latest.json`.
6. Review and publish the draft release. The installed app then checks the public latest-release feed.

## Current development state

The in-app updater, UI, permissions, release workflow, and release-only updater-artifact configuration are committed. The release workflow intentionally stops with a clear error until the one-time signing key setup is complete. This prevents unsigned or unverified updates from being offered.
