#!/usr/bin/env python3
"""Fail unless every slice in docs/security/THREAT_MODEL_DELTAS.md has a threat delta and negative
tests that exist, and every store migration from 0007 on is covered (REQ-SEC-005)."""

import os
import pathlib
import re
import sys

root = pathlib.Path(os.environ.get("JARVIS_ROOT", pathlib.Path(__file__).resolve().parent.parent))
doc = root / "docs/security/THREAT_MODEL_DELTAS.md"
errors = []
if not doc.exists():
    sys.exit("missing docs/security/THREAT_MODEL_DELTAS.md")
text = doc.read_text()
sections = re.split(r"^### ", text, flags=re.M)[1:]
if not sections:
    errors.append("no slice sections")
for sec in sections:
    title = sec.splitlines()[0]
    if "- Threat delta:" not in sec:
        errors.append(f"{title}: no threat delta")
    tests = re.findall(r"- Negative test: `([^`]+)::([A-Za-z0-9_]+)`", sec)
    if not tests:
        errors.append(f"{title}: no negative test")
    for path, fn in tests:
        f = root / path
        if not f.exists() or not re.search(rf"\bfn {re.escape(fn)}\b", f.read_text()):
            errors.append(f"{title}: negative test {path}::{fn} does not exist")
mig = root / "core/crates/jarvis-store/migrations"
for m in sorted(mig.glob("*.sql")):
    n = int(m.name[:4])
    if n >= 7 and f"migration {m.name[:4]}" not in text and f"migrations {m.name[:4]}" not in text:
        errors.append(f"migration {m.name} is not covered by a threat model delta")
if errors:
    print("threat model check FAILED:\n  " + "\n  ".join(errors))
    sys.exit(1)
print(f"threat model: {len(sections)} slices, all negative tests exist")
