#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 The Grimoire Authors
"""Select the canary tags `prune.yml` deletes, from a package's tag list on stdin.

    scripts/release_prune_select.py --keep N < tags

Selects every `<X.Y.Z>-canary_<UTC>` build except the N newest across all versions. Once every
build of one `<X.Y.Z>-canary` is selected, its rolling tag is selected with them, when the listing
has it. A tag that fits no canary shape is ignored, so releases and other tags are never selected.
One tag per line on stdout, and nothing at all when none is selected.

Exit codes: 0 selected (possibly nothing), 64 a bad argument.
"""

from __future__ import annotations

import argparse
import re
import sys
from collections.abc import Iterable
from datetime import UTC, datetime

STAMP = "%Y%m%d%H%M%S"
CANARY_BUILD = re.compile(r"^([0-9]+\.[0-9]+\.[0-9]+)-canary_([0-9]{14})$")


def _built_at(stamp: str) -> datetime | None:
    try:
        return datetime.strptime(stamp, STAMP).replace(tzinfo=UTC)
    except ValueError:
        return None


def select_canary(tags: Iterable[str], keep: int) -> list[str]:
    tags = list(tags)
    builds: list[tuple[datetime, str]] = []
    families: dict[str, list[str]] = {}
    for tag in tags:
        match = CANARY_BUILD.match(tag)
        built = _built_at(match.group(2)) if match else None
        if match and built is not None:
            builds.append((built, tag))
            families.setdefault(f"{match.group(1)}-canary", []).append(tag)
    chosen = {tag for _, tag in sorted(builds, reverse=True)[keep:]}
    # A rolling tag shares its digest with the family's newest build; prune refuses that build
    # unless the rolling tag is in the same delete set.
    for rolling, family in families.items():
        if rolling in tags and all(build in chosen for build in family):
            chosen.add(rolling)
    return sorted(chosen)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--keep", type=int, required=True, help="newest builds to keep")
    args = parser.parse_args(argv)
    # Keeping none would delete the build the rolling tag serves.
    if args.keep < 1:
        print("release_prune_select: --keep must be >= 1", file=sys.stderr)
        return 64
    tags = [line.strip() for line in sys.stdin if line.strip()]
    sys.stdout.write("".join(f"{tag}\n" for tag in select_canary(tags, args.keep)))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
