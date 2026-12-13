# FilePorter production build

The `production` branch of **fileporter-backend** and the `production`
branch of **fileporter-frontend** together make the release. Check them out
side by side:

```
fileporter-backend/    (this repo, branch production)
fileporter-frontend/   (yash-681/fileporter-frontend, branch production)
```

## What differs from development

| Area | Development (`develop`) | Production (`production`) |
|---|---|---|
| Top bar | Mode (Development / Normal), Platform switch, "Screen notes" | Removed |
| Window | Fake window frame in Development mode | Removed; the real OS window only |
| Browser prototype | Mock data, sample duplicates/rules, "future" Insights screens | Removed; outside the desktop app the page only says to open the app |
| Sidebar | Insights group (Storage Analytics, AI Suggestions, Document Search, QR Pairing), version 0.0.1 | Insights removed; real app version |
| Settings | "Backend and platform" card (contract version, database state) | "About FilePorter" (version, where removed files go) |
| Error messages | "The backend returned…" | Plain language |
| Data folder | `FILEPORTER_DATA_DIR` override allowed | Always the per-user app data folder |
| Trash | `FILEPORTER_TRASH_DIR` override allowed | Always the system Trash / Recycle Bin |
| Device key | 0600 file | System keychain (macOS Keychain, Windows Credential Manager) |
| Test hooks | `--features e2e` | Not compiled in |
| `withGlobalTauri` | on | off |
| Frontend `src-tauri` placeholder shell, Tauri CLI dependency | present | removed (the real shell is in this repo) |

## Build the installers

Requirements: Rust (stable), Node 22, and on Windows the WebView2 runtime
(installed by the installer if missing).

```bash
cd fileporter-frontend && npm ci && npm run build
cd ../fileporter-backend && npx @tauri-apps/cli@2 build
```

Output in `target/release/bundle/`:
- macOS: `macos/FilePorter.app`, `dmg/FilePorter_<version>_<arch>.dmg`
- Windows: `msi/FilePorter_<version>_x64_en-US.msi`, `nsis/FilePorter_<version>_x64-setup.exe`

CI does the same for both OSs on every push to `production`
(`.github/workflows/release.yml`) and uploads the installers and the test
reports as artifacts.

## End-to-end test

```bash
cargo build --release -p fileporter --features e2e,custom-protocol
node e2e/run.mjs --app target/release/fileporter --out /tmp/fp-e2e
```

It starts two instances (the second is the "other computer" for sharing),
clicks through every screen of the real app with a throwaway test folder,
and writes `report.html` with screenshots. See `e2e/clickthrough.js` for
the steps. `node e2e/report.mjs out.html <run> <run> --notes notes.json`
combines runs from several OSs into one report.

## Before publishing (not done in this repository)

1. **Code signing.**
   - macOS: a Developer ID Application certificate, then notarization (`APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID`, `APPLE_CERTIFICATE` for `tauri build`). Without it Gatekeeper blocks the app ("cannot be opened because the developer cannot be verified").
   - Windows: an Authenticode certificate (EV recommended), set in `bundle.windows.certificateThumbprint` or via `signCommand`. Without it SmartScreen warns on first run.
2. **Licence agreement.** `docs/legal/EULA.md` is a draft for legal review. Once approved, show it in the installers: `bundle.windows.nsis.license` / `bundle.windows.wix.license` and `bundle.macOS.dmg` (licence in the DMG).
3. **Privacy notice.** `docs/legal/PRIVACY.md` (draft) describes what the app stores and sends.
4. **Version.** The app is `0.1.0` (`Cargo.toml`, `tauri.conf.json`). Set the release number in both.
5. **Updates.** No auto-update is configured. Add `tauri-plugin-updater` with a signing key if needed.
6. **Sign-off.** `docs/legal/RELEASE_SIGNOFF.md`.
