#!/usr/bin/env python3
from pathlib import Path
import sys

root = Path(__file__).resolve().parents[1]
installer = (root / "install.sh").read_text()
sections = {
    "operations": ("# BEGIN BUNDLED OPERATIONS\n", "\n# END BUNDLED OPERATIONS"),
    "tui": ("# BEGIN BUNDLED TUI\n", "\n# END BUNDLED TUI"),
}
for name, (start_marker, end_marker) in sections.items():
    try:
        start = installer.index(start_marker) + len(start_marker)
        end = installer.index(end_marker, start)
    except ValueError:
        print(f"missing {name} bundle markers", file=sys.stderr)
        raise SystemExit(1)
    bundled = installer[start:end] + "\n"
    source = (root / "scripts" / "installer" / f"{name}.sh").read_text()
    if bundled != source:
        print(f"install.sh bundled {name} differs from source module", file=sys.stderr)
        raise SystemExit(1)
print("installer bundle synchronized")
