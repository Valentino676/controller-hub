# Secure in-app updates

Controller Hub uses the official Tauri v2 updater plugin and signed Windows NSIS update bundles. Development updates and stable releases use separate GitHub Release feeds.

## How updates work

1. The installed app checks the feed embedded in that build (development or stable).
2. The user sees the new version inside Controller Hub.
3. On confirmation, Tauri downloads and verifies the signed updater bundle.
4. The Windows installer applies the update and the app relaunches.
5. Profiles and settings stay in the per-user app config directory.

The Windows updater package is an NSIS archive (`.nsis.zip`) accompanied by a `.sig` signature. Tauri also produces the normal setup `.exe` as a build output. Users who are already on the relevant update channel do not need to download or run that setup executable for each update; the app installs the signed updater package itself.

## Signing is mandatory

Tauri updater signatures cannot be disabled. The repository must contain only the public key. The private key and its optional password must be stored as GitHub Actions secrets:

- `TAURI_SIGNING_PRIVATE_KEY`
- `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`

Never commit the private key, include it in the app, or paste it into source files.

The same permanent public key is configured in Base64 form in all three Tauri configurations:
- `src-tauri/tauri.conf.json` for local/default startup.
- `src-tauri/tauri.release.conf.json` for stable releases.
- `src-tauri/tauri.dev.conf.json` for development updates.

The `pubkey` field is the Base64 encoding of the complete two-line text from the `.pub` file (including the `untrusted comment` line and the `R...` key line). Do not paste the decoded plaintext directly into this field. The workflows validate this format before compiling the Windows bundle.

Keep a secure offline backup of the private key. Existing signed installations are tied to this key; losing it prevents future updates.

## Development update channel

Normal pushes to `main` run frontend validation and Rust tests only. They do not build a Windows installer.

To publish a development update intentionally:

1. Open **Actions → Publish signed Controller Hub development update**.
2. Select **Run workflow**.
3. Enter the next stable release line, initially `0.2.0`. The workflow appends an increasing `-dev.RUN_NUMBER.RUN_ATTEMPT` version automatically.
4. Run the workflow. It builds and signs the app using `tauri.dev.conf.json`, then updates the prerelease with tag `dev` and its `latest.json` feed.
5. The installed development-channel app checks this feed from its **Updates prüfen** button and can install the update in place.

The workflow is manual by design; code pushes alone do not publish development updates. Each time you deliberately run it, GitHub builds a fresh signed update package. This is required because the application code must be compiled into a new package before it can be installed. It does not require the user to reinstall the setup executable each time.

### First-time development-channel installation

An existing installation that was built without the development endpoint cannot switch channels automatically. Install the setup `.exe` from the first successful development workflow once. After that bootstrap installation, later development updates can be installed from inside Controller Hub.

Use the same base version throughout one development cycle. For example, use `0.2.0` for all `0.2.0-dev.*` updates. After publishing stable `0.2.0`, use `0.2.1` for the next development cycle. A stable release `0.2.0` sorts newer than its `0.2.0-dev.*` prereleases.

## Stable release channel

The stable app continues to use:

`https://github.com/Valentino676/controller-hub/releases/latest/download/latest.json`

Before tagging a stable release, set the same stable SemVer version in `package.json`, `src-tauri/Cargo.toml` and `src-tauri/tauri.conf.json` (for example `0.2.0`). The stable release workflow checks that the `v`-prefixed tag matches all three values, builds signed NSIS updater artifacts, and creates a draft GitHub Release with `latest.json`. Review and publish that draft release.

## Key setup

Generate the signing pair once with:

```powershell
npm.cmd run tauri signer generate -- -w "$env:USERPROFILE\.tauri\controller-hub.key"
```

Add the private key file contents and its password (if set) to the Actions secrets named above. Put only the Base64-encoded complete public `.pub` file content in the base Tauri config and both channel overlays. Never publish or share the private key.
