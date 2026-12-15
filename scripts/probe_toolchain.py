#!/usr/bin/env python3
"""Toolchain probe (REQ-TEC-003, REQ-REPO-002).

Detects prerequisites and writes a versioned matrix. It NEVER installs software and never
elevates privileges. Exit status: 0 = all required tools present, 1 = missing prerequisites.
"""

from __future__ import annotations

import json
import platform
import shutil
import subprocess
import sys
from datetime import UTC, datetime
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "docs" / "evidence" / "toolchain-matrix.json"

# name -> (version command, required on this host class)
TOOLS: dict[str, tuple[list[str], str]] = {
    "git": (["git", "--version"], "all"),
    "rustc": (["rustc", "--version"], "all"),
    "cargo": (["cargo", "--version"], "all"),
    "uv": (["uv", "--version"], "all"),
    "protoc": (["protoc", "--version"], "all"),
    "buf": (["buf", "--version"], "all"),
    "just": (["just", "--version"], "all"),
    "gitleaks": (["gitleaks", "version"], "all"),
    "swift": (["swift", "--version"], "macos"),
    "xcodebuild": (["xcodebuild", "-version"], "macos"),
    "dotnet": (["dotnet", "--version"], "all"),
    "docker": (["docker", "--version"], "optional"),
    "psql": (["psql", "--version"], "optional"),
}


def _probe(cmd: list[str]) -> tuple[bool, str]:
    if shutil.which(cmd[0]) is None:
        return False, ""
    try:
        res = subprocess.run(  # noqa: S603
            cmd, capture_output=True, text=True, timeout=30, check=False
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        return False, f"probe failed: {type(exc).__name__}"
    out = (res.stdout or res.stderr).strip().splitlines()
    return res.returncode == 0, out[0] if out else ""


def _gpu() -> dict[str, object]:
    """GPU backend as the OS reports it (no probing of throughput)."""
    if platform.system() != "Darwin" or shutil.which("system_profiler") is None:
        return {"probed": False}
    try:
        res = subprocess.run(
            ["system_profiler", "SPDisplaysDataType", "-json"],  # noqa: S607
            capture_output=True,
            text=True,
            timeout=30,
            check=False,
        )
        items = json.loads(res.stdout).get("SPDisplaysDataType", [])
    except (OSError, subprocess.TimeoutExpired, ValueError):
        return {"probed": False}
    return {
        "probed": True,
        "backend": "Metal",
        "devices": [
            {
                "model": i.get("sppci_model", ""),
                "cores": i.get("sppci_cores", ""),
                "metal": i.get("spdisplays_mtlgpufamilysupport", ""),
            }
            for i in items
        ],
    }


def _sdk() -> dict[str, str]:
    out: dict[str, str] = {}
    for key, cmd in {
        "xcode": ["xcodebuild", "-version"],
        "macos_sdk": ["xcrun", "--show-sdk-version"],
        "swift": ["swift", "--version"],
    }.items():
        ok, v = _probe(cmd)
        if ok:
            out[key] = v
    return out


def main() -> int:
    system = platform.system().lower()
    host_class = {"darwin": "macos", "windows": "windows"}.get(system, "linux")
    rows, missing = [], []
    for name, (cmd, scope) in TOOLS.items():
        ok, version = _probe(cmd)
        required = scope in ("all", host_class)
        rows.append({"tool": name, "present": ok, "version": version, "required": required})
        if required and not ok:
            missing.append(name)
    matrix = {
        "schema": "jarvis.toolchain-matrix/2",
        "generated_utc": datetime.now(UTC).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "host": {
            "os": platform.system(),
            "os_release": platform.release(),
            "os_version": platform.mac_ver()[0] or platform.version(),
            "arch": platform.machine(),
            "python": platform.python_version(),
        },
        "tools": rows,
        "sdk": _sdk(),
        "gpu": _gpu(),
        "providers": [
            {
                "provider": "nvidia-nim",
                "role": "primary (explicit owner opt-in)",
                "compatibility": "declared by the inference gateway; verified only by owner-run live calls, never by this probe",
            },
            {
                "provider": "anthropic-claude",
                "role": "optional, disabled by default, budgeted",
                "compatibility": "not probed",
            },
            {
                "provider": "local-llama.cpp/onnx",
                "role": "local simple tasks and embeddings",
                "compatibility": "no model installed on this host",
            },
        ],
        "missing_required": missing,
        "limitations": [
            "Tool versions, SDK and the GPU the OS reports; throughput, audio hardware and provider quota are not probed.",
            "Exact minimum supported versions are not established: only this host is recorded.",
            "Windows toolchain (WinUI 3 / Windows App SDK) is not probeable from this host.",
        ],
    }
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(json.dumps(matrix, indent=2) + "\n", encoding="utf-8")
    for r in rows:
        mark = "ok     " if r["present"] else ("MISSING" if r["required"] else "absent ")
        print(f"{mark} {r['tool']:<10} {r['version']}")
    if missing:
        print(f"missing required prerequisites: {', '.join(missing)}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
