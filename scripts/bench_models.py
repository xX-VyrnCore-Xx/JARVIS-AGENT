#!/usr/bin/env python3
"""Measures candidate NVIDIA NIM chat models on the registered dataset's VALIDATION split (never test).

Few-shot context is taken from the TRAIN split only. Quality = share of gold leaf fields reproduced exactly.
Latency = median wall-clock per request. Nothing is estimated: a model that fails reports its failures.
The key is injected by the environment's network proxy (or read from NVIDIA_API_KEY); it is never printed or stored.
Rate stays below the project cap (ADR-005: < 40 RPM) at 30 requests per minute.
"""

import argparse
import json
import os
import statistics
import time
import urllib.request
from pathlib import Path

URL = "https://integrate.api.nvidia.com/v1/chat/completions"
ROOT = Path(__file__).resolve().parent.parent / "eval/registry/jarvis-mixed/1.0.0"


def load(name):
    return [
        json.loads(ln) for ln in (ROOT / f"{name}.jsonl").read_text().splitlines() if ln.strip()
    ]


def leaves(v, p=""):
    if isinstance(v, dict):
        for k, x in sorted(v.items()):
            yield from leaves(x, f"{p}/{k}")
    elif isinstance(v, list):
        for i, x in enumerate(v):
            yield from leaves(x, f"{p}[{i}]")
    else:
        yield p, v


def prompt(train, ex):
    shots = [t for t in train if t["domain"] == ex["domain"]]
    seen, picks = set(), []
    for t in shots:  # one example per scenario, three scenarios
        if t["scenario_id"] not in seen and len(picks) < 3:
            seen.add(t["scenario_id"])
            picks.append(t)
    lines = [
        "Rispondi SOLO con un oggetto JSON, nello stesso formato degli esempi. Nessun testo extra.",
        "",
    ]
    for t in picks:
        lines += [
            f"INPUT: {json.dumps(t['input'], ensure_ascii=False)}",
            f"OUTPUT: {json.dumps(t['expected'], ensure_ascii=False)}",
            "",
        ]
    lines += [f"INPUT: {json.dumps(ex['input'], ensure_ascii=False)}", "OUTPUT:"]
    return "\n".join(lines)


def call(model, text, timeout, max_tokens=400):
    body = json.dumps(
        {
            "model": model,
            "messages": [{"role": "user", "content": text}],
            "max_tokens": max_tokens,
            "temperature": 0,
        }
    ).encode()
    headers = {"Content-Type": "application/json"}
    if os.environ.get("NVIDIA_API_KEY"):
        headers["Authorization"] = "Bearer " + os.environ["NVIDIA_API_KEY"]
    req = urllib.request.Request(URL, body, headers)
    t0 = time.monotonic()
    with urllib.request.urlopen(req, timeout=timeout) as r:  # noqa: S310 - fixed https URL
        data = json.load(r)
    return data["choices"][0]["message"].get("content") or "", int((time.monotonic() - t0) * 1000)


def parse(s):
    a, b = s.find("{"), s.rfind("}")
    try:
        return json.loads(s[a : b + 1])
    except Exception:
        return None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--models", required=True)
    ap.add_argument("--per-domain", type=int, default=2, help="validation examples per domain")
    ap.add_argument("--timeout", type=int, default=60)
    ap.add_argument(
        "--max-tokens",
        type=int,
        default=400,
        help="reasoning models need more than the default to reach an answer",
    )
    ap.add_argument("--out", required=True)
    a = ap.parse_args()
    train, val = load("train"), load("validation")
    chosen, counts = [], {}
    for e in val:
        if counts.get(e["domain"], 0) < a.per_domain:
            counts[e["domain"]] = counts.get(e["domain"], 0) + 1
            chosen.append(e)
    report = {"split": "validation", "examples": len(chosen), "models": {}}
    for m in a.models.split(","):
        lat, hit, tot, fail, per, codes = [], 0, 0, 0, {}, {}
        for e in chosen:
            time.sleep(2.0)
            try:
                out, ms = call(m, prompt(train, e), a.timeout, a.max_tokens)
            except Exception as x:
                fail += 1
                codes[str(getattr(x, "code", type(x).__name__))] = (
                    codes.get(str(getattr(x, "code", type(x).__name__)), 0) + 1
                )
                continue
            lat.append(ms)
            got = dict(leaves(parse(out) or {}))
            gl = list(leaves(e["expected"]))
            ok = sum(1 for p, v in gl if got.get(p) == v)
            hit += ok
            tot += len(gl)
            d = per.setdefault(e["domain"], [0, 0])
            d[0] += ok
            d[1] += len(gl)
        report["models"][m] = {
            "max_tokens": a.max_tokens,
            "quality": round(hit / tot, 4) if tot else None,
            "invocable": fail < len(chosen),
            "fields": tot,
            "failures": fail,
            "failure_codes": codes,
            "latency_ms_median": int(statistics.median(lat)) if lat else None,
            "per_domain": {k: round(v[0] / v[1], 3) for k, v in sorted(per.items())},
        }
        print(
            m,
            report["models"][m]["quality"],
            report["models"][m]["latency_ms_median"],
            "ms",
            "fail",
            fail,
            flush=True,
        )
    Path(a.out).write_text(json.dumps(report, indent=2, ensure_ascii=False))


if __name__ == "__main__":
    main()
