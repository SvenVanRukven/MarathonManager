"""Test distro and cluster choices without root, packages, or a running service."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


SETUP = Path(__file__).resolve().parents[1] / "scripts/setup-postgres.sh"


class LinuxSetup(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="Linux setup ")
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def shell(self, script, success=True):
        # Intercept every privileged operation, including a potential initdb.
        result = subprocess.run(
            ["bash", "-c", """
                source "$1"
                as_root() {
                    case $1 in
                        ls|test) "$@" ;;
                        *) echo "root: $*" ;;
                    esac
                }
                as_postgres() {
                    case $1 in
                        test|cat) "$@" ;;
                        *) echo "postgres: $*" ;;
                    esac
                }
            """ + script, "setup-test", str(SETUP)],
            cwd=self.root, env={"PATH": os.defpath, "HOME": str(self.root)},
            text=True, capture_output=True,
        )
        self.assertEqual(result.returncode == 0, success, result.stdout + result.stderr)
        return result.stdout + result.stderr

    def test_family_uses_id_and_id_like(self):
        for name, like, expected in [
            ("ubuntu", "debian", "apt"), ("debian", "", "apt"),
            ("linuxmint", "ubuntu debian", "apt"), ("cachyos", "", "pacman"),
            ("arch", "", "pacman"), ("endeavouros", "arch", "pacman"),
        ]:
            with self.subTest(name=name):
                self.assertEqual(self.shell(f'family_for "{name}" "{like}"').strip(), expected)
        self.assertIn("No automatic installer", self.shell("family_for other ''", False))

    def test_package_managers_only_install_missing_packages(self):
        mocks = """
            has() { return 1; }
            has_file_chooser() { return 1; }
            dpkg-query() { return 1; }
            pacman() { return 1; }
        """
        apt = self.shell(mocks + "install_packages apt yes yes no")
        self.assertIn("apt-get update", apt)
        self.assertIn("postgresql postgresql-client", apt)
        self.assertIn("xdg-desktop-portal-gtk", apt)
        self.assertNotIn("build-essential", apt)
        self.assertNotIn("protobuf", apt)
        arch = self.shell(mocks + "install_packages pacman yes yes no")
        self.assertIn("pacman -S --needed postgresql", arch)
        self.assertIn("libxkbcommon", arch)
        self.assertIn("xdg-desktop-portal-gtk", arch)
        self.assertNotIn("protobuf", arch)
        self.assertNotIn("rustup", arch)
        kde = self.shell(mocks + "has_file_chooser() { return 0; }; install_packages pacman yes no no")
        self.assertNotIn("xdg-desktop-portal-gtk", kde)
        self.assertNotIn("xdg-desktop-portal", self.shell(mocks + "install_packages apt no yes no"))
        (self.root / "Cargo.toml").touch()
        apt_source = self.shell(mocks + "apt-cache() { return 1; }; install_packages apt yes no no")
        self.assertIn("protobuf-compiler libprotobuf-dev", apt_source)
        source = self.shell(mocks + "install_packages pacman yes no no")
        self.assertIn("base-devel", source)
        self.assertIn("protobuf", source)
        self.assertNotIn("postgresql", source)
        existing = self.shell("pacman() { return 0; }; install_packages pacman yes yes no")
        self.assertNotIn("root:", existing)

    def test_arch_init_only_for_empty_directory(self):
        command = """
            start_service() { echo "start: $1"; }
            postgres() { echo "postgres (PostgreSQL) 18.7"; }
            start_arch "$PWD"
        """
        fresh = self.shell(command)
        self.assertIn("postgres: initdb", fresh)
        self.assertIn("--auth-local=peer --auth-host=scram-sha-256", fresh)
        self.assertIn("start: new", fresh)
        (self.root / ".partial").touch()
        self.assertIn("Refusing", self.shell(command, False))
        version = self.root / "PG_VERSION"
        version.write_text("17\n")
        self.assertIn("pg_upgrade", self.shell(command, False))
        version.write_text("18\n")
        existing = self.shell(command)
        self.assertNotIn("initdb", existing)
        self.assertIn("start: existing", existing)

    def test_debian_starts_only_the_requested_cluster(self):
        result = self.shell("""
            pg_lsclusters() { printf '15 old 5433 down postgres\\n16 rink 5432 down postgres\\n'; }
            start_debian
        """)
        self.assertEqual(result.strip(), "root: pg_ctlcluster 16 rink start")
        other = self.shell("pg_lsclusters() { echo '16 custom 5440 down'; }; start_debian", False)
        self.assertNotIn("root:", other)

    def test_preview_never_executes_install_commands_or_dotenv(self):
        scripts = self.root / "scripts"
        scripts.mkdir()
        (scripts / SETUP.name).write_text(SETUP.read_text())
        (self.root / ".env").write_text("export LOCAL_DATABASE_URL=$(touch ran-dotenv)\n")
        preview = self.shell("""
            source scripts/setup-postgres.sh
            family_for() { echo pacman; }
            pacman() { return 1; }
            main --desktop --dry-run
        """)
        self.assertIn("skipping local database", preview)
        self.assertNotIn("postgresql", preview.lower())
        self.assertFalse((self.root / "ran-dotenv").exists())

    def test_preexisting_profile_is_not_overwritten_for_a_missing_role(self):
        profile = self.root / "postgres.env"
        profile.write_text("keep this file")
        self.assertIn("existing settings", self.shell("admin() { :; }; provision postgres.env 5432", False))
        self.assertEqual(profile.read_text(), "keep this file")


if __name__ == "__main__":
    unittest.main()
