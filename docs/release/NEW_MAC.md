# JARVIS on a new Mac

Nothing in JARVIS depends on the Mac it was built on. The private repository and the release are the whole project; your data travels in one backup file.

## 1. Install the app

1. Download `JARVIS-<version>-macos-arm64.dmg` from the private repository's Releases (`gh release download` or the browser, signed in to GitHub).
2. Check it: `shasum -a 256 JARVIS-<version>-macos-arm64.dmg` must equal the SHA-256 in the release notes.
3. Open the DMG and drag JARVIS to Applications. The app is ad-hoc signed and not notarized: the first time, right-click → **Open**.

Requirements: Apple Silicon (arm64) and macOS 15 or later. An Intel Mac is not supported by the release (the bundled engine is arm64 only); building for Intel is not covered here.

The app contains the Core and PostgreSQL 17. Nothing else has to be installed.

## 2. Bring your data over (on the old Mac, before you delete anything)

1. JARVIS → Settings (⌘,) → **Dati e privacy** → *Passare a un nuovo Mac*.
2. Choose a password (at least 10 characters) and press **Crea il backup…**. Keep the password: it is never stored and cannot be recovered.
3. Copy the `.jarvisbackup` file to the new Mac (AirDrop, external drive, your own cloud).

The file holds the database and the encryption keys, sealed with your password (PBKDF2-HMAC-SHA256, 600 000 iterations, AES-256-GCM). It does not include the NVIDIA NIM key or downloaded models.

## 3. Restore on the new Mac

1. Open JARVIS for the first time. On the welcome screen open **Ho già JARVIS su un altro Mac**, choose the file, enter the password, press **Ripristina**.
2. The restore only works on a fresh install (no data yet). A wrong password or a damaged file changes nothing.
3. Re-enter what is not in the backup: the NIM key (Settings → Modello) and the Google connection (Settings or Connectors), and download the speech model again (Settings → Modelli locali).

Without a backup, a new Mac simply starts empty: nothing is lost from the repository, only your personal data.

## 4. Rebuilding from source (only if you want to build the app yourself)

On a Mac with Xcode (Command Line Tools are not enough for the Metal/Swift builds):

```bash
git clone https://github.com/xX-VyrnCore-Xx/JARVIS-AGENT.git && cd JARVIS-AGENT
brew install just protobuf bufbuild/buf/buf gitleaks uv minisign postgresql@17 dotnet
curl https://sh.rustup.rs -sSf | sh        # rust-toolchain.toml pins the exact version
just ci                                    # the full gate; nothing is installed by it
scripts/build_release_dmg.sh <version>     # writes dist/JARVIS-<version>-macos-arm64.dmg
scripts/verify_dmg.sh dist/JARVIS-<version>-macos-arm64.dmg
```

Build bundles outside iCloud-synced folders (the script already uses `/private/tmp`). Tool versions used for a build are recorded by `just probe` in `docs/evidence/toolchain-matrix.json`.

## 5. Release signing keys

The release DMG is ad-hoc signed; no private key is needed to build or install it. The older source-tarball flow (`scripts/release.sh`) signs `SHA256SUMS` with a minisign key kept **outside** the repository (`~/.jarvis/signing/minisign.key`). That key exists only on the Mac that created it. On a new Mac, either copy it over a channel you trust or generate a new one (`minisign -G`), replace `release/minisign.pub` and note the change in the changelog. Never commit a private key.
