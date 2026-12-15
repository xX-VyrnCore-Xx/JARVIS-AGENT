# Extension SDK (platform API 1)

Status: contracts and conformance checks exist; there is no out-of-process extension runner yet (REQ-EXT-003 is open).

## Manifest
`id` (3–40 chars, lowercase, digits, `-`), `version` (`major.minor.patch`, no leading zeros), `api_min`/`api_max` (must include the platform API, currently 1), `artifact_hash` (sha-256 hex of the artifact), `deps` (`id`, minimum version; no self or cyclic dependencies), `permissions` (unique, lowercase dotted names, no wildcards), `limits` (memory 1–1024 MiB, CPU 1–600000 ms, network flag), `entrypoint` (relative path inside the artifact, no `..`), `rollback_safe` (data written stays readable by the previous version).

## Lifecycle
stage (validate, hash, API range, dependencies, cycle) → isolated test result → owner activation naming the granted permissions → active. An upgrade that requests permissions the active version does not hold stays pending until the owner grants them. A failed update is quarantined, its runs are cancelled and its leases end; the previous version returns only if the failed one declared `rollback_safe`.

## Conformance
`jarvis_domain::extension::conformance(manifest, artifact)` returns the list of failed checks (empty = pass). `sample_manifest` is a fixture for SDK examples and tests only.
