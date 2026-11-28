"""Fails when RustSec lists a vulnerability in Cargo.lock, unless audit-exceptions.toml accepts it
for now. Needs cargo-audit on PATH. A lockfile to read in place of Cargo.lock may be named."""
import datetime
import json
import os
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LONGEST = datetime.timedelta(days=90)


def problems(found, exceptions, today):
    """What to fix: vulnerabilities as cargo-audit lists them, less the exceptions that hold."""
    accepted, lines = {}, []
    for number, exception in enumerate(exceptions, 1):
        key = (exception.get("id"), exception.get("package"))
        expires = exception.get("expires")
        if not all(key) or not str(exception.get("reason", "")).strip():
            lines.append(f"exception {number}: give its id, package and reason")
        elif type(expires) is not datetime.date:
            lines.append(f"{key[0]}: give the date its exception expires")
        elif expires > today + LONGEST:
            lines.append(f"{key[0]}: an exception lasts at most {LONGEST.days} days")
        else:
            accepted[key] = expires
    listed = set()
    for vulnerability in found:
        advisory, package = vulnerability["advisory"], vulnerability["package"]
        key = (advisory["id"], package["name"])
        listed.add(key)
        patched = ", ".join(vulnerability["versions"]["patched"]) or "none yet"
        named = f"{advisory['id']} {package['name']} {package['version']}: {advisory['title']} (patched: {patched})"
        if key not in accepted:
            lines.append(named)
        elif accepted[key] < today:
            lines.append(f"{named}; its exception expired on {accepted[key]}")
    for key in accepted.keys() - listed:
        lines.append(f"{key[0]} {key[1]}: no longer found; remove its exception")
    return lines


def main():
    lockfile = sys.argv[1] if len(sys.argv) > 1 else str(ROOT / "Cargo.lock")
    command = ["cargo-audit", "audit", "--json", "--file", lockfile]
    if database := os.environ.get("ADVISORY_DB"):
        command += ["--db", database]
    audit = subprocess.run(command, cwd=ROOT, capture_output=True, text=True)
    try:
        report = json.loads(audit.stdout)
    except ValueError:
        sys.exit(f"cargo-audit did not report:\n{audit.stderr}")
    for kind, warnings in report["warnings"].items():
        for warning in warnings:
            package, advisory = warning["package"], warning.get("advisory") or {}
            print(f"{kind}: {package['name']} {package['version']} {advisory.get('id', '')}")
    with open(ROOT / "audit-exceptions.toml", "rb") as file:
        exceptions = tomllib.load(file).get("exception", [])
    today = datetime.datetime.now(datetime.timezone.utc).date()
    if lines := problems(report["vulnerabilities"]["list"], exceptions, today):
        sys.exit("Dependencies to fix, or to accept in audit-exceptions.toml:\n" + "\n".join(lines))
    print(f"{report['lockfile']['dependency-count']} dependencies, no unaccepted vulnerability")


if __name__ == "__main__":
    main()
