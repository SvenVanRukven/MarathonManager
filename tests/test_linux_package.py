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
            self.assertTrue((app / "assets/marathon-manager.png").is_file())
            self.assertTrue((app / "assets/marathon-manager-48.png").is_file())
            self.assertTrue(os.access(app / "scripts/install-desktop.sh", os.X_OK))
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

    def test_desktop_installer_writes_shortcut_for_folder_with_spaces(self):
        repo = Path(__file__).resolve().parents[1]
        with tempfile.TemporaryDirectory(prefix="desk home ") as directory:
            home = Path(directory)
            app = home / "Marathon Manager"
            (app / "scripts").mkdir(parents=True)
            (app / "assets").mkdir()
            (app / "scripts/run.sh").write_text("#!/bin/sh\n")
            (app / "scripts/install-desktop.sh").write_bytes(
                (repo / "scripts/install-desktop.sh").read_bytes()
            )
            os.chmod(app / "scripts/install-desktop.sh", 0o755)
            for name in (
                "marathon-manager.png",
                "marathon-manager-48.png",
                "marathon-manager-128.png",
            ):
                (app / "assets" / name).write_bytes((repo / "assets" / name).read_bytes())
            env = os.environ.copy()
            env["HOME"] = str(home)
            env["XDG_DATA_HOME"] = str(home / "share")
            env.pop("XDG_DESKTOP_DIR", None)
            output = subprocess.check_output(
                [app / "scripts/install-desktop.sh"], env=env, text=True,
            )
            shortcut = home / "Desktop" / "MarathonManager.desktop"
            menu = home / "share" / "applications" / "marathon-manager.desktop"
            self.assertTrue(shortcut.is_file())
            self.assertEqual(shortcut.read_bytes(), menu.read_bytes())
            text = shortcut.read_text()
            self.assertIn('Name=MarathonManager', text)
            self.assertIn(f"Icon={app / 'assets/marathon-manager.png'}", text)
            self.assertIn("StartupWMClass=marathon-manager", text)
            self.assertIn(f'Exec="{app / "scripts/run.sh"}"', text)
            self.assertTrue((home / "share/icons/hicolor/256x256/apps/marathon-manager.png").is_file())
            self.assertIn(str(shortcut), output)


if __name__ == "__main__":
    unittest.main()
