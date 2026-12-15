# Threat register (REQ-THR-001, REQ-THR-002)

Living register seeded from `06-security/THREAT_MODEL.md`. Fields per REQ-THR-001: assets,
attacker assumption, trust boundary, likelihood (L), impact (I), owner, mitigation, residual risk.
Likelihood/impact are initial qualitative estimates (Low/Med/High), to be calibrated; they are not measurements.

| ID | Threat | Assets | Attacker assumption | Boundary | L | I | Owner | Mitigation (planned milestone) | Residual risk |
|---|---|---|---|---|---|---|---|---|---|
| T-001 | Spoofed client/worker | Core state | Local process or LAN host | client↔Core | M | H | owner | Pairing, scoped identity, expiry (M01) | Compromised paired device |
| T-002 | Tampered command/approval | Approvals | MITM, replay | client↔Core | M | H | owner | TLS, digest binding, revision, nonce (M01) | Compromised endpoint |
| T-003 | Repudiation / audit tamper | Audit log | Local admin | Core↔storage | L | M | owner | Hash-chained audit + anchor (M01) | Root on the Core host |
| T-004 | Information disclosure to provider | Prompts, files | Provider/log access | Core↔egress | M | H | owner | Classification, egress policy, vault, canary tests (M01–M02) | Provider-side retention |
| T-005 | Denial of service / quota exhaustion | Availability, NIM quota | Runaway agent | Core internal | M | M | owner | Bounded queues, deadlines, <40 RPM cap (M01–M02); envelope payload cap implemented in M00 | Local resource exhaustion |
| T-006 | Privilege escalation via tools | Host, files | Malicious model output | Core↔workers | M | H | owner | Default deny, broker, sandbox (M01, M04) | OS-level sandbox escape |
| T-007 | Indirect prompt injection | Agent actions | Web/email content | content↔Core | H | H | owner | Untrusted-content boundaries, deterministic enforcement (M02+) | Novel injection patterns |
| T-008 | Supply-chain compromise | Build, runtime | Malicious dependency | build | M | H | owner | Lockfiles (M00: Cargo.lock, uv.lock, NuGet lock), SBOM/signing (M00/M11, NOT_RUN) | Zero-day in pinned dep |
| T-009 | Secret committed to repo | Credentials | Developer error | source control | M | H | owner | `.gitignore`, gitleaks gate (M00, PASS locally), vault (M01) | Secret in untracked/local history |
| T-010 | Lost device | Session tokens | Thief | client | L | H | owner | OS secure storage, revocation (M01, M03) | Unlocked device |
| T-011 | Duplicate remote effect | External systems | Crash/retry | Core↔connector | M | M | owner | Idempotency, reconciliation, UNKNOWN_EFFECT class (M01+) | Non-idempotent providers |
| T-012 | Paid-service cost leakage | Money | Misconfig/bug | Core↔provider | L | H | owner | FREE_ONLY deny-by-default, budget reservation (M02) | Provider billing outside local control |
| T-013 | Tampered or counterfeit macOS installer | Owner's Mac, data | Attacker re-hosts or modifies the DMG | distribution | M | H | owner | SHA-256 sums signed with minisign (`release/minisign.pub`), `scripts/verify_release.sh`; app is ad-hoc signed only (no Developer ID, not notarized) | Gatekeeper cannot vouch for the app; the owner must verify the signature/checksum |
| T-014 | Local engine data readable by another process of the same user | Database, keys, NIM key | Malware running as the owner | Core host | M | H | owner | Data under the user's Application Support (0700), keys and provider key files 0600, database on a Unix socket only (no TCP), content sealed at rest | Same-user malware can read the key file next to the data; Keychain-backed key storage is not implemented |
| T-015 | Bundled third-party runtime (PostgreSQL 17, ICU, OpenSSL, zstd, lz4, krb5, gettext) goes stale | Local database | Known CVE in a bundled library | build/runtime | M | M | owner | Versions recorded by the SBOM and the build log; rebuild picks up current Homebrew formulae | No automatic update channel; the owner must install a newer release |

## Residual limitations acknowledged (REQ-THR-002)

Not mitigated by this design and not claimed as solved: compromised OS or administrator, provider-side
data retention after TLS termination, GUI-automation mistakes, and physical access to an unlocked machine.
Every release risk register must repeat these until the owner accepts them explicitly.

## Review rule

Every new privileged capability (connector, tool, worker, extension) adds or amends a row here in the same PR
(AT-THR-001, AT-SEC-005). M00 added no privileged capability: the only code is contract bindings,
pure envelope validation and fixture tests.
