#!/usr/bin/env bash
# AT-REPO-003 / AT-SECPOL-003 (partial): prove the secret scanner detects a planted canary
# in a throwaway directory, and that the repository itself is clean. No real secret is used.
set -euo pipefail
cd "$(dirname "$0")/.."

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
# Runtime-generated GitHub-PAT-shaped canary (never stored in the repository).
canary="ghp_$(python3 -c "import secrets, string; print(''.join(secrets.choice(string.ascii_letters + string.digits) for _ in range(36)))")"
printf 'token = "%s"\n' "$canary" >"$tmp/leak.toml"

if gitleaks dir "$tmp" --no-banner --redact --exit-code 7 >/dev/null 2>&1; then
    echo "FAIL: scanner did not detect the planted canary" >&2
    exit 1
fi
echo "ok: scanner detects planted canary"

gitleaks dir . --config .gitleaks.toml --no-banner --redact
echo "ok: repository working tree is clean"
