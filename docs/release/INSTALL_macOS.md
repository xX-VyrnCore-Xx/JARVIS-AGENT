# Installing JARVIS on macOS

Requirements: Apple silicon Mac, macOS 15 or later, about 400 MB of free disk space. Nothing else needs to be installed:
the app contains the JARVIS Core and its own PostgreSQL 17.

1. Download `JARVIS-<version>-macos-arm64.dmg` and, optionally, check it:
   ```sh
   shasum -a 256 -c JARVIS-<version>-macos-arm64.dmg.sha256
   ```
2. Open the DMG and **drag JARVIS onto the Applications folder** shown in the window.
3. Eject the disk image and open JARVIS from Applications.
4. First launch only: the app is ad-hoc signed and not notarized, so macOS may refuse the double-click.
   Right-click JARVIS → **Open** → **Open**, or go to System Settings → Privacy & Security → **Open Anyway**.
5. The setup assistant runs once: it creates the private database and encryption keys, optionally asks for
   microphone access, and optionally a NVIDIA NIM API key (stored in a 0600 file, never logged).

Where things live: `~/Library/Application Support/JARVIS` (data, keys, logs) and `~/.jarvis/run` (sockets).
Quitting the app stops the Core and the database. To remove everything: drag JARVIS to the Trash and delete the
Application Support folder above (this permanently deletes your data and keys).

Troubleshooting: logs are in `~/Library/Application Support/JARVIS/logs/` (`core.log`, `postgres.log`).
