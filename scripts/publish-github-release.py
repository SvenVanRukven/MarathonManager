#!/usr/bin/env python3
"""Publish the Linux and Windows ZIPs of the Cargo version as a GitHub release.

python3 scripts/publish-github-release.py path/to/zips

The directory must contain:
  marathon-manager-<version>-linux-x64.zip
  marathon-manager-<version>-windows-x64.zip
  marathon-manager-<version>-linux-x64.flatpak
  marathon-manager-<version>-windows-x64.msi

The script writes SHA256SUMS next to those files and creates tag v<version>.
"""

import hashlib
import subprocess
import sys
import tomllib
from pathlib import Path


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    folder = Path(sys.argv[1])
    root = Path(__file__).resolve().parents[1]
    version = tomllib.loads((root / "Cargo.toml").read_text())["package"]["version"]
    names = [
        f"marathon-manager-{version}-linux-x64.zip",
        f"marathon-manager-{version}-windows-x64.zip",
        f"marathon-manager-{version}-linux-x64.flatpak",
        f"marathon-manager-{version}-windows-x64.msi",
    ]
    assets = []
    lines = []
    for name in names:
        path = folder / name
        if not path.is_file():
            sys.exit(f"Missing {path}")
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        lines.append(f"{digest}  {name}")
        assets.append(path)
    sums = folder / "SHA256SUMS"
    sums.write_text("\n".join(lines) + "\n")
    tag = f"v{version}"
    notes = (
        f"MarathonManager {version}.\n\n"
        "Windows installer: run the MSI. It installs MarathonManager and PostgreSQL.\n"
        "Linux installer: flatpak install --user the Flatpak file. It includes PostgreSQL.\n"
        "ZIP downloads remain available for a folder install.\n"
        "A packaged ZIP desk can install a later release from GitHub."
    )
    subprocess.run(
        [
            "gh",
            "release",
            "create",
            tag,
            *[str(path) for path in assets],
            str(sums),
            "--repo",
            "SvenVanRukven/MarathonManager",
            "--title",
            f"MarathonManager {version}",
            "--notes",
            notes,
        ],
        check=True,
    )


if __name__ == "__main__":
    main()
