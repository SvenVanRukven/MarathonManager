"""Build the Linux ZIP from a release binary and its dependency notices.

python3 scripts/package-linux.py target/release/marathon-manager licenses/ desk.zip
"""

import argparse
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("notices", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[1]
    notices = [p for p in args.notices.rglob("*") if p.is_file() and not p.is_symlink()]
    if not notices:
        parser.error("Supply a directory of third-party license notices")

    # Ship the documented entry point, never Cargo.toml, .env or a working tree.
    files = {name: root / name for name in (
        "README.md", ".env.example", "scripts/run.sh", "scripts/setup-postgres.sh",
        "scripts/install-desktop.sh",
        "assets/marathon-manager.png", "assets/marathon-manager-48.png",
        "assets/marathon-manager-128.png", "assets/marathon-manager.svg",
        "docs/race-rules.md", "docs/live-timing.md", "docs/apparatuur.md",
        "adapters/x2/CMakeLists.txt", "adapters/x2/reader.cpp",
        "supabase/check-live-timing.sql",
        "samples/recorded-race.json",
        "samples/decoder.jsonl", "bolt/liveTiming.ts", "bolt/sample-board.json",
        "bolt/BOLT-PROMPT.md", "bolt/liveTiming.test.ts", "bolt/package.json",
        "bolt/package-lock.json", "bolt/liveOperators.ts", "bolt/liveOperators.test.ts",
        "bolt/BOLT-OPERATORS-PROMPT.md",
    )}
    for migration in (root / "supabase/migrations").glob("*.sql"):
        files[migration.relative_to(root).as_posix()] = migration
    for path in notices:
        files["licenses/" + path.relative_to(args.notices).as_posix()] = path
    files["marathon-manager"] = args.binary
    for path in files.values():
        if not path.is_file():
            parser.error(f"Missing package input: {path}")
    with ZipFile(args.output, "x", ZIP_DEFLATED) as archive:
        for name, path in files.items():
            entry = ZipInfo.from_file(path, "marathon-manager/" + name, strict_timestamps=False)
            entry.create_system = 3
            executable = name in (
                "marathon-manager", "scripts/run.sh", "scripts/setup-postgres.sh",
                "scripts/install-desktop.sh",
            )
            entry.external_attr = (0o100755 if executable else 0o100644) << 16
            archive.writestr(entry, path.read_bytes(), compress_type=ZIP_DEFLATED)


if __name__ == "__main__":
    main()
