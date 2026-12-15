#!/usr/bin/env python3
"""Requirement-register consistency (AT-TEST-001: every normative requirement maps to an AT).

Checks that every `### REQ-X-NNN` heading in the specification documents:
  * appears exactly once in the register of 01-foundation/REQUIREMENTS.md,
  * names an acceptance test `AT-X-NNN` in its own section and in the register,
and that the register lists no unknown requirement. It does not judge implementation status.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REGISTER = ROOT / "01-foundation" / "REQUIREMENTS.md"
HEADING = re.compile(r"^### (REQ-[A-Z]+-\d+)\b", re.M)
ROW = re.compile(
    r"^\| (REQ-[A-Z]+-\d+) \| \[[A-Z_]+\]\([^)]*\) \| (M\d\d) \| (AT-[A-Z]+-\d+) \| (\w+) \|", re.M
)
VALID_STATUS = {"NOT_RUN", "PASS", "FAIL", "BLOCKED"}


def main() -> int:
    errors: list[str] = []
    spec: dict[str, tuple[Path, str]] = {}
    for md in ROOT.rglob("*.md"):
        rel = md.relative_to(ROOT)
        if rel.parts[0] in {"docs", "node_modules"} or md == REGISTER:
            continue
        text = md.read_text(encoding="utf-8")
        parts = HEADING.split(text)
        # parts: [pre, id1, body1, id2, body2, ...]
        for rid, body in zip(parts[1::2], parts[2::2], strict=True):
            if rid in spec:
                errors.append(f"{rid} defined twice: {spec[rid][0]} and {rel}")
            spec[rid] = (rel, body)
    rows = ROW.findall(REGISTER.read_text(encoding="utf-8"))
    reg: dict[str, tuple[str, str, str]] = {}
    for rid, ms, at, status in rows:
        if rid in reg:
            errors.append(f"{rid} listed twice in register")
        reg[rid] = (ms, at, status)
        if status not in VALID_STATUS:
            errors.append(f"{rid}: invalid status {status}")
    for rid, (rel, body) in spec.items():
        if rid not in reg:
            errors.append(f"{rid} ({rel}) missing from register")
            continue
        expected_at = "AT-" + rid[len("REQ-") :]
        if reg[rid][1] != expected_at:
            errors.append(f"{rid}: register AT {reg[rid][1]} != {expected_at}")
        if expected_at not in body:
            errors.append(f"{rid} ({rel}): section does not name {expected_at}")
        tgt = re.search(r"\*\*Target:\*\* (M\d\d)", body)
        if not tgt or tgt.group(1) != reg[rid][0]:
            errors.append(
                f"{rid}: target mismatch spec={tgt.group(1) if tgt else None} register={reg[rid][0]}"
            )
    for rid, (rel, body) in spec.items():
        ev = re.search(r"\*\*Evidence status:\*\* (\w+)", body)
        if rid in reg and (not ev or ev.group(1) != reg[rid][2]):
            errors.append(
                f"{rid} ({rel}): evidence status {ev.group(1) if ev else None}"
                f" != register {reg[rid][2]}"
            )
    for rid in reg:
        if rid not in spec:
            errors.append(f"{rid} in register but no normative section found")
    if errors:
        for e in sorted(errors):
            print("FAIL", e, file=sys.stderr)
        return 1
    print(f"requirements ok: {len(spec)} requirements, {len(reg)} register rows")
    return 0


if __name__ == "__main__":
    sys.exit(main())
