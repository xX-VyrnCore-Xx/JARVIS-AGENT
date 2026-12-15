# Releasing

```sh
scripts/build_release_dmg.sh <version>        # app + bundled engine + DMG (ad-hoc signed), under dist/
scripts/verify_dmg.sh dist/JARVIS-<version>-macos-arm64.dmg   # mount, layout, signature, engine start x2
git tag -a v<version> -m "JARVIS <version>" && git push origin v<version>
JARVIS_EXTRA_ARTIFACTS="dist/JARVIS-<version>-macos-arm64.dmg" scripts/release.sh v<version>
scripts/verify_release.sh dist/v<version>     # minisign signature, then every checksum
gh release create v<version> dist/v<version>/* --title "JARVIS <version>" --notes-file <notes>
```

`release.sh` produces the source archive, the CycloneDX SBOMs, `SHA256SUMS` and its minisign signature
(`release/minisign.pub` is the public key; the secret key never enters the repository).
The DMG is built from a clean tree outside iCloud-synced folders (File Provider attributes break `codesign`).
No Developer ID certificate exists, so there is no notarization; see `docs/security/RELEASE_RISK_REGISTER_0.3.0.md`.
