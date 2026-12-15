"""Loader for generated ``jarvis.v1`` bindings (REQ-COM-001, REQ-REPO-001).

Bindings are generated from ``contracts/proto`` by ``scripts/gen_contracts_py.py`` into the
git-ignored ``gen/`` directory. This package holds no handwritten domain logic: validation
lives only in the Rust Core (REQ-TEC-002).
"""

from __future__ import annotations

import importlib
import sys
from pathlib import Path

_GEN = Path(__file__).parent / "gen"


def load() -> tuple[object, object]:
    """Import and return the generated ``common_pb2`` and ``health_pb2`` modules."""
    if not (_GEN / "jarvis" / "v1" / "common_pb2.py").exists():
        msg = "bindings not generated; run `just gen-py` (scripts/gen_contracts_py.py)"
        raise RuntimeError(msg)
    if str(_GEN) not in sys.path:
        sys.path.insert(0, str(_GEN))
    common = importlib.import_module("jarvis.v1.common_pb2")
    health = importlib.import_module("jarvis.v1.health_pb2")
    return common, health
