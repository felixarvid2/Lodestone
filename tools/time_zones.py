#!/usr/bin/env python3
"""Write crates/lode-js/src/dom/web/time_zones.txt from the system's IANA time zone database.

One line per rule: the POSIX TZ string in force from now on, then every zone name with it. The
data is in the public domain. Usage: python3 tools/time_zones.py [/usr/share/zoneinfo]
"""

import collections
import pathlib
import sys

root = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "/usr/share/zoneinfo")
zones = {}
for line in (root / "tzdata.zi").read_text().splitlines():
    field = line.split()
    if field and field[0] == "Z":
        zones[field[1]] = field[1]
    elif field and field[0] == "L":
        # A link names its target, which some systems install without the link.
        zones[field[2]] = field[1]
rules = collections.defaultdict(list)
for name in sorted(zones.keys() - {"Factory", "UTC"}):
    target = name
    while zones[target] != target:
        target = zones[target]
    data = (root / target).read_bytes()
    rules[data.rstrip(b"\n").rsplit(b"\n", 1)[1].decode("ascii")].append(name)
out = pathlib.Path(__file__).parent.parent / "crates/lode-js/src/dom/web/time_zones.txt"
out.write_text("".join(f"{rule} {' '.join(names)}\n" for rule, names in sorted(rules.items())))
