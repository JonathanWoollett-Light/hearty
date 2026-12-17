#!/usr/bin/env python3
"""Check that the README's charts show a benchmark of this version of hearty.

    python scripts/chart_stamp.py

`plot_benchmarks.py --docs` writes docs/charts/stamp.json beside the charts
it draws: which source the benchmark measured (the git trees of
SOURCE_PATHS at the benchmarked commit), the SHA-256 of every chart, and the
hero chart's alt text in the README. This checks all three against the
checkout and exits non-zero, saying what to redraw, if any differs. CI runs it
on release pull requests, so a release waits until the charts are current.

Git tree ids, not commit SHAs: a tree id names the content, so it survives the
rebase merges the master ruleset makes and the release commit, which changes
only Cargo.toml, Cargo.lock and CHANGELOG.md. Dependencies and the toolchain
aren't part of it, or every Dependabot release would need a benchmark run.

Needs only the standard library and git.
"""

from __future__ import annotations

import hashlib
import html
import json
import re
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
DOCS_DIR = REPO / "docs" / "charts"
STAMP = DOCS_DIR / "stamp.json"
README = REPO / "README.md"
# The README's hero image: its alt text, then the rest of its tag.
README_HERO = re.compile(r'(<img alt=")[^"]*(" src="[^"]*/docs/charts/light/hero\.png")')
# What the charts measure: a change to any of these needs a new benchmark.
# benches/workshop_mods.rs records the same paths in results.json.
SOURCE_PATHS = ("benches", "src")
REDRAW = "cargo bench --bench workshop_mods && python scripts/plot_benchmarks.py --docs"


def git(*args: str) -> str:
    """Runs git in the repository, returning its stdout."""
    return subprocess.run(
        ["git", *args], cwd=REPO, check=True, capture_output=True, text=True
    ).stdout.strip()


def trees(rev: str = "HEAD") -> dict[str, str]:
    """The git tree of each of SOURCE_PATHS at `rev`."""
    return {path: git("rev-parse", f"{rev}:{path}") for path in SOURCE_PATHS}


def images() -> dict[str, str]:
    """The SHA-256 of each chart in docs/charts, by its path there."""
    return {
        path.relative_to(DOCS_DIR).as_posix(): hashlib.sha256(path.read_bytes()).hexdigest()
        for path in sorted(DOCS_DIR.glob("*/*.png"))
    }


def hero_alt() -> str | None:
    """The README's alt text for the hero chart, unescaped."""
    match = README_HERO.search(README.read_text(encoding="utf-8"))
    return html.unescape(match[0][len(match[1]) : -len(match[2])]) if match else None


def write(source: dict) -> None:
    """Writes the stamp for the charts now in docs/charts, drawn from a
    benchmark of `source` (results.json's `hearty_source`)."""
    stamp = {
        "about": "Written by scripts/plot_benchmarks.py --docs, checked by scripts/chart_stamp.py.",
        "alt": hero_alt(),
        "benchmarked_commit": source["commit"],
        "images": images(),
        "trees": source["trees"],
    }
    STAMP.write_text(json.dumps(stamp, indent=2, sort_keys=True) + "\n", encoding="utf-8", newline="\n")


def problems() -> list[str]:
    """What makes the charts out of date, or nothing."""
    if not STAMP.is_file():
        return [f"{STAMP.relative_to(REPO).as_posix()} is missing"]
    stamp = json.loads(STAMP.read_text(encoding="utf-8"))
    found = []
    commit = stamp.get("benchmarked_commit", "an unknown commit")
    recorded = stamp.get("trees", {})
    for path, tree in trees().items():
        if recorded.get(path) != tree:
            found.append(f"{path}/ has changed since the charts' benchmark (of {commit})")
    if stamp.get("images") != images():
        found.append("the charts in docs/charts aren't the ones the stamp records (redraw them with --docs, not by hand)")
    if stamp.get("alt") != hero_alt():
        found.append("the README's alt text for the hero chart isn't the one the stamp records")
    return found


def main() -> int:
    found = problems()
    if not found:
        print("The README's charts show a benchmark of this version of hearty.")
        return 0
    print("The README's charts are out of date:", file=sys.stderr)
    for problem in found:
        print(f"- {problem}", file=sys.stderr)
    print(f"Redraw them with `{REDRAW}` on a clean checkout and commit them as `docs:`.", file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main())
