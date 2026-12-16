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

The Tauri CLI writes a private key and a corresponding `.pub` public-key file. Keep a secure offline backup of the private key. Add the private-key file contents and the password (if set) to the repository's Actions secrets. The public-key file contents are safe to publish and must be placed in `src-tauri/tauri.conf.json` as `plugins.updater.pubkey`.

Only after the public key and GitHub secrets are configured should signed updater artifacts and release publishing be enabled. Existing signed installations are tied to this key; losing it prevents future updates.

## Current development state

The updater integration, UI, permissions, and GitHub Releases endpoint are prepared. Automatic checking is deliberately disabled in CI until the permanent signing key is installed. This prevents a test build from pretending that unsigned or unverified updates are safe.
