#!/usr/bin/env python3
"""Copies PostgreSQL 17 into <dest> and makes it relocatable: every non-system dylib is copied next to the
binaries and the load paths are rewritten to @loader_path, then everything is ad-hoc signed.
usage: bundle_postgres.py <postgres prefix> <dest>   (dest gets bin/ lib/ share/)"""
import os, re, shutil, subprocess, sys
from pathlib import Path

prefix = Path(sys.argv[1]).resolve(); dest = Path(sys.argv[2])
BINS = ["postgres", "initdb", "pg_ctl", "pg_dump", "pg_restore", "pg_isready", "psql", "createdb"]
subprocess.run(["chmod", "-R", "u+w", str(dest)], capture_output=True)
shutil.rmtree(dest, ignore_errors=True)
(dest / "bin").mkdir(parents=True); (dest / "lib").mkdir()

def deps(p):
    out = subprocess.run(["otool", "-L", str(p)], capture_output=True, text=True, check=True).stdout.splitlines()[1:]
    return [l.split()[0] for l in out]

def system(d): return d.startswith(("/usr/lib/", "/System/"))

copied = {}  # real path -> name in dest/lib
def ensure(real):
    real = Path(os.path.realpath(real))
    if real in copied: return copied[real]
    name = real.name
    shutil.copy2(real, dest / "lib" / name); os.chmod(dest / "lib" / name, 0o755)
    copied[real] = name
    for sib in real.parent.iterdir():  # keep the version aliases (libicudata.79.dylib -> libicudata.79.1.dylib)
        if sib.is_symlink() and Path(os.path.realpath(sib)) == real and not (dest / "lib" / sib.name).exists():
            os.symlink(name, dest / "lib" / sib.name)
    for d in deps(real):
        if not system(d) and not d.startswith("@"): ensure(d)
        elif d.startswith("@loader_path/"): ensure(real.parent / d[len("@loader_path/"):])
    return name

def fix(target, rel):
    """rel: path prefix from the file to dest/lib."""
    for d in deps(target):
        if system(d) or d.startswith("@"): continue
        subprocess.run(["install_name_tool", "-change", d, f"@loader_path/{rel}/{Path(os.path.realpath(d)).name}", str(target)], check=True, capture_output=True)

for b in BINS:
    src = prefix / "bin" / b
    if not src.exists(): continue
    shutil.copy2(src, dest / "bin" / b)
    for d in deps(src):
        if not system(d) and not d.startswith("@"): ensure(d)
for b in BINS:
    t = dest / "bin" / b
    if t.exists(): fix(t, "../lib")
for f in list((dest / "lib").glob("*.dylib")):
    subprocess.run(["install_name_tool", "-id", f"@loader_path/{f.name}", str(f)], check=True, capture_output=True)
    fix(f, ".")
# Server-side loadable modules (dict_snowball, plpgsql, ...) live in lib/postgresql.
src_mod = prefix / "lib" / "postgresql"; (dest / "lib" / "postgresql").mkdir()
for f in src_mod.glob("*.dylib"):
    t = dest / "lib" / "postgresql" / f.name; shutil.copy2(f, t); os.chmod(t, 0o755)
    for d in deps(t):
        if not system(d) and not d.startswith("@"): ensure(d)
    fix(t, "..")
for f in list((dest / "lib").glob("*.dylib")): fix(f, ".")
shutil.copytree(prefix / "share" / "postgresql", dest / "share" / "postgresql", symlinks=False)
subprocess.run(["chmod", "-R", "u+w", str(dest)], check=True)  # Homebrew installs read-only
# Drop what a runtime never needs.
for pat in ["share/postgresql/man", "share/postgresql/doc"]: shutil.rmtree(dest / pat, ignore_errors=True)
for f in dest.rglob("*.dylib"):
    subprocess.run(["install_name_tool", "-id", f"@loader_path/{f.name}", str(f)], check=True, capture_output=True)
for f in [*dest.rglob("*.dylib"), *(dest / "bin").iterdir()]:
    subprocess.run(["codesign", "--force", "--sign", "-", str(f)], check=True, capture_output=True)
leftover = [str(f) for f in [*dest.rglob("*.dylib"), *(dest / "bin").iterdir()] for d in deps(f) if d.startswith("/opt/homebrew")]
if leftover: sys.exit(f"unrelocated references: {leftover[:5]}")
print("postgres bundled:", dest, f"{sum(f.stat().st_size for f in dest.rglob('*') if f.is_file())//1048576} MiB")
