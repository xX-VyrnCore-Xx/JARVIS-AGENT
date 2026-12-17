#!/usr/bin/env python3
"""Architecture boundary checks (AT-ARC-001, REQ-TEC-002, REQ-VIS-002).

1. Domain crates must not depend on provider SDKs, HTTP clients, UI or DB drivers.
2. No Electron/Tauri/embedded-web shells in native app trees (ADR-003).
3. Core crate dependency graph (path deps) must be acyclic.
"""

from __future__ import annotations

import json
import os
import re
import sys
import tomllib
from pathlib import Path

# JARVIS_ROOT lets the negative self-test (scripts/test_policies.sh) point at a doctored copy.
ROOT = Path(os.environ.get("JARVIS_ROOT") or Path(__file__).resolve().parents[1])
CRATES = ROOT / "core" / "crates"
DOMAIN_CRATES = {"jarvis-domain"}
DENY = {
    "reqwest",
    "hyper",
    "ureq",
    "isahc",
    "surf",
    "async-openai",
    "anthropic",
    "openai",
    "sqlx",
    "diesel",
    "tokio-postgres",
    "postgres",
    "rusqlite",
    "axum",
    "tonic",
    "tauri",
    "wry",
    "winit",
    "eframe",
    "egui",
    "slint",
}
FORBIDDEN_APP_MARKERS = ("electron", "tauri", "webview2", "cef", "wkwebview-shell")


def direct_lock_text(text: str) -> str:
    """NuGet lock file reduced to its direct dependencies.

    Transitive packages are not a shell choice: WindowsAppSDK pulls Microsoft.Web.WebView2 in by itself,
    while the app is native WinUI 3. Only what the project references on its own is judged."""
    try:
        data = json.loads(text)
    except ValueError:
        return text
    kept = []
    for framework in data.get("dependencies", {}).values():
        kept += [name for name, v in framework.items() if v.get("type") != "transitive"]
    return " ".join(kept)


def deps_of(manifest: dict) -> set[str]:
    names: set[str] = set()
    for key in ("dependencies", "build-dependencies"):
        names |= set(manifest.get(key, {}))
    return names


def main() -> int:
    errors: list[str] = []
    graph: dict[str, set[str]] = {}
    for toml in sorted(CRATES.glob("*/Cargo.toml")):
        m = tomllib.loads(toml.read_text(encoding="utf-8"))
        name = m["package"]["name"]
        deps = deps_of(m)
        graph[name] = {d for d in deps if "path" in (m.get("dependencies", {}).get(d) or {})}
        if name in DOMAIN_CRATES:
            bad = sorted(deps & DENY)
            if bad:
                errors.append(f"{name}: forbidden dependencies in domain crate: {bad}")
    # cycle detection
    state: dict[str, int] = {}

    def visit(n: str, trail: list[str]) -> None:
        if state.get(n) == 1:
            errors.append("dependency cycle: " + " -> ".join([*trail, n]))
            return
        if state.get(n) == 2:
            return
        state[n] = 1
        for d in graph.get(n, ()):
            visit(d, [*trail, n])
        state[n] = 2

    for n in graph:
        visit(n, [])

    for app in ("macos", "windows"):
        base = ROOT / "apps" / app
        if not base.exists():
            continue
        for f in base.rglob("*"):
            if f.is_file() and f.suffix in {
                ".json",
                ".csproj",
                ".swift",
                ".xml",
                ".toml",
                ".plist",
            }:
                text = f.read_text(encoding="utf-8", errors="ignore").lower()
                if f.name == "packages.lock.json":
                    text = direct_lock_text(text)
                for marker in FORBIDDEN_APP_MARKERS:
                    if re.search(rf"\b{re.escape(marker)}\b", text):
                        errors.append(f"{f.relative_to(ROOT)}: forbidden shell marker '{marker}'")
    if errors:
        for e in errors:
            print("FAIL", e, file=sys.stderr)
        return 1
    print(f"architecture ok: {len(graph)} core crates checked")
    return 0


if __name__ == "__main__":
    sys.exit(main())
