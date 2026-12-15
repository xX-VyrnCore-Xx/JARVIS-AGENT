# Releasing

A release has exactly **one** asset: the DMG. The app inside contains everything else (Core, PostgreSQL, SBOM, notices, public key).

```sh
scripts/build_release_dmg.sh <version>                          # app + engine + SBOM + DMG, under dist/
scripts/verify_dmg.sh dist/JARVIS-<version>-macos-arm64.dmg     # layout, signature, secret scan, engine start x2
git tag -a v<version> -m "JARVIS <version>" && git push origin v<version>
gh release create v<version> dist/JARVIS-<version>-macos-arm64.dmg --title "JARVIS <version>" --notes-file <notes>   # put the SHA-256 in the notes
```

The DMG is built from a clean tree outside iCloud-synced folders (File Provider attributes break `codesign`).
No Developer ID certificate exists, so there is no notarization; see `docs/security/RELEASE_RISK_REGISTER_0.3.0.md`.
`scripts/release.sh` (source archive, SBOMs, minisign-signed checksums) remains available for audits but its files are not published.
