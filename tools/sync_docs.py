#!/usr/bin/env python3
# Copyright (c) 2026 VVF contributors
# SPDX-License-Identifier: MIT
"""Keep canonical PAMPER supporting content aligned with its maintained evidence."""
import argparse
import json
import os
import re
from pathlib import Path

MARKER = "## Supporting engineering content\n\n"
ROOT = Path(__file__).resolve().parent.parent


def rebased(source, destination):
    def link(match):
        target = match.group(2)
        if ":" in target or target.startswith("#"):
            return match.group(0)
        name, separator, anchor = target.partition("#")
        relative = Path(os.path.relpath((source.parent/name).resolve(), destination.parent)).as_posix()
        return "[" + match.group(1) + "](" + relative + (separator+anchor if separator else "") + ")"
    return re.sub(r"\[([^]]+)\]\(([^)]+)\)", link, source.read_text(encoding="utf-8"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true", help="refresh copied supporting content; default only checks")
    args = parser.parse_args()
    changed = []
    for record in sorted((ROOT/".pamper/records").glob("*.json")):
        metadata = json.loads(record.read_text(encoding="utf-8"))
        destination = ROOT/"docs"/(metadata["id"]+".md")
        old = destination.read_text(encoding="utf-8")
        if MARKER not in old:
            raise ValueError(f"missing supporting-content boundary: {destination}")
        sources = [ROOT/path for path in metadata["evidence"] if path.endswith(".md")]
        new = old.split(MARKER)[0] + MARKER + "\n\n".join(rebased(source,destination).rstrip() for source in sources) + "\n"
        if old != new:
            changed.append(str(destination.relative_to(ROOT)))
            if args.write:
                destination.write_text(new,encoding="utf-8")
    if changed:
        print(("Updated: " if args.write else "Stale: ") + ", ".join(changed))
    else:
        print("Canonical supporting content matches maintained evidence.")
    return 0 if args.write or not changed else 1


if __name__ == "__main__":
    raise SystemExit(main())
