"""Launcher regression test. Run with python3 tests/test_linux_package.py."""

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


@unittest.skipUnless(sys.platform.startswith("linux"), "Linux distribution")
class LinuxPackage(unittest.TestCase):
    def test_unzipped_launcher_uses_bundled_binary_without_cargo(self):
        repo = Path(__file__).resolve().parents[1]
        with tempfile.TemporaryDirectory(prefix="desk release ") as directory:
            root = Path(directory)
            binary = root / "desk"
            binary.write_text('#!/bin/sh\nprintf "%s\\n" "$PWD" "$@"\n')
            notices = root / "licenses"
            notices.mkdir()
            (notices / "notice").write_text("Test notice")
            package = root / "desk.zip"
            subprocess.run([sys.executable, repo / "scripts/package-linux.py", binary, notices, package], check=True)
            subprocess.run(["unzip", "-q", package], cwd=root, check=True)
            app = root / "marathon-manager"
            self.assertFalse((app / "Cargo.toml").exists())
            self.assertFalse((app / ".env").exists())
            self.assertTrue((app / "supabase/check-live-timing.sql").is_file())
            self.assertTrue((app / "docs/apparatuur.md").is_file())
            self.assertTrue((app / "adapters/x2/reader.cpp").is_file())
            self.assertTrue((app / "adapters/x2/CMakeLists.txt").is_file())
            self.assertFalse(list(app.rglob("MylapsSDK.*")))
            self.assertFalse((app / "tests").exists())
            for source in ("liveOperators.ts", "liveOperators.test.ts", "BOLT-OPERATORS-PROMPT.md"):
                self.assertTrue((app / "bolt" / source).is_file())
            for migration in (repo / "supabase/migrations").glob("*.sql"):
                self.assertEqual((app / migration.relative_to(repo)).read_bytes(), migration.read_bytes())
            setup = app / "scripts/setup-postgres.sh"
            self.assertTrue(os.access(setup, os.X_OK))
            # Observe launcher dispatch without installing anything on the host.
            setup.write_text('#!/bin/bash\nprintf "setup: %s\\n" "$*"\n')
            preview = subprocess.check_output(
                [app / "scripts/run.sh", "--setup", "--dry-run"], cwd=root, text=True,
            )
            self.assertEqual(preview.strip(), "setup: --desktop --dry-run")
            first = subprocess.check_output(
                [app / "scripts/run.sh", "--setup", "--", "two words"], cwd=root, text=True,
            )
            self.assertEqual(first.splitlines(), ["setup: --desktop", str(app), "two words"])
            result = subprocess.check_output(
                [app / "scripts/run.sh", "two words"], cwd=root,
                env={"PATH": os.defpath}, text=True,
            )
            self.assertEqual(result.splitlines(), [str(app), "two words"])


if __name__ == "__main__":
    unittest.main()
