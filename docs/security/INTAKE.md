# Vulnerability and incident intake (REQ-SECPOL-001)

JARVIS is a private single-owner system with no public surface in M00 (no listener, no account, no deployment).

* **Channel:** the owner reports to and receives reports from themself through the private repository's issue
  tracker marked *confidential* (or, before a remote exists, an entry in `docs/security/INCIDENTS.md` — not yet
  created; created on first incident). No proof-of-concept secrets or live credentials may be attached.
* **Contact for the owner-controlled channel:** to be configured by the owner before any external access
  (remote API, pairing, connector) is enabled — **owner action pending**. The AT states the channel must exist
  *before external access is enabled*; none is enabled in M00.
* **Handling:** triage per `06-security/INCIDENT_RESPONSE.md`; a critical finding blocks the affected release path
  (REQ-SECPOL-003); exposed secrets are rotated first, then redacted from history and recorded.
* **Scope:** only assets the owner owns or has authorized (REQ-SECPOL-002).
