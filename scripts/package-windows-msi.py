#!/usr/bin/env python3
"""Build the Windows MSI that installs MarathonManager and a private PostgreSQL.

python3 scripts/package-windows-msi.py marathon-manager.exe output.msi
"""

import hashlib
import shutil
import subprocess
import sys
import tomllib
import urllib.request
import uuid
import zipfile
from pathlib import Path
from xml.sax.saxutils import escape

PG_URL = "https://get.enterprisedb.com/postgresql/postgresql-17.12-1-windows-x64-binaries.zip"
PG_SHA256 = "a2cd8a774389347b70be7748ac4a37ef43cb6ee539c5fc3e85ae264b15e4a04c"
UPGRADE = "3c8e1d72-6a4b-4f19-9d55-7b1e0c4a8f20"
NS = uuid.UUID(UPGRADE)


def download(cache: Path) -> Path:
    cache.mkdir(parents=True, exist_ok=True)
    archive = cache / "postgresql-17.12-1-windows-x64-binaries.zip"
    if not archive.is_file() or hashlib.sha256(archive.read_bytes()).hexdigest() != PG_SHA256:
        urllib.request.urlretrieve(PG_URL, archive)
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    if digest != PG_SHA256:
        sys.exit(f"PostgreSQL archive checksum mismatch: {digest}")
    return archive


def copy_pgsql(archive: Path, dest: Path) -> None:
    with zipfile.ZipFile(archive) as zipped:
        for info in zipped.infolist():
            name = info.filename.replace("\\", "/")
            if not name.startswith("pgsql/") or name.endswith("/"):
                continue
            # The desk needs the server and client tools, not the documentation set.
            relative = name[len("pgsql/") :]
            if relative.startswith(("doc/", "include/", "pgAdmin", "StackBuilder")):
                continue
            target = dest / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            with zipped.open(info) as source, target.open("wb") as output:
                shutil.copyfileobj(source, output)


def component_id(relative: str) -> str:
    return "C" + uuid.uuid5(NS, relative).hex


def file_id(relative: str) -> str:
    return "F" + uuid.uuid5(NS, "file:" + relative).hex


def dir_id(relative: str) -> str:
    return "D" + uuid.uuid5(NS, "dir:" + relative).hex


def harvest(stage: Path) -> tuple[str, list[str]]:
    children: dict[str, list[str]] = {"": []}
    files: dict[str, list[Path]] = {"": []}
    for path in sorted(stage.rglob("*")):
        relative = path.relative_to(stage).as_posix()
        parent = path.parent.relative_to(stage).as_posix()
        if parent == ".":
            parent = ""
        if path.is_dir():
            children.setdefault(parent, []).append(relative)
            children.setdefault(relative, [])
            files.setdefault(relative, [])
        elif path.is_file():
            files.setdefault(parent, []).append(path)

    components: list[str] = []

    def render_dir(relative: str, indent: str) -> str:
        name = "MarathonManager" if relative == "" else Path(relative).name
        ident = "INSTALLDIR" if relative == "" else dir_id(relative)
        lines = [f'{indent}<Directory Id="{ident}" Name="{escape(name)}">']
        for child in children.get(relative, []):
            lines.append(render_dir(child, indent + "  "))
        for path in files.get(relative, []):
            file_rel = path.relative_to(stage).as_posix()
            cid = component_id(file_rel)
            components.append(cid)
            lines.append(
                f'{indent}  <Component Id="{cid}" Guid="{uuid.uuid5(NS, "guid:" + file_rel)}" Win64="yes">'
            )
            lines.append(
                f'{indent}    <File Id="{file_id(file_rel)}" Source="{escape(path.as_posix())}" KeyPath="yes" />'
            )
            lines.append(f"{indent}  </Component>")
        lines.append(f"{indent}</Directory>")
        return "\n".join(lines)

    return render_dir("", "        "), components


def main() -> None:
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    binary = Path(sys.argv[1])
    output = Path(sys.argv[2])
    root = Path(__file__).resolve().parents[1]
    version = tomllib.loads((root / "Cargo.toml").read_text())["package"]["version"]
    cache = Path("/tmp/mm-installer-cache")
    stage = Path("/tmp/mm-msi-stage")
    if stage.exists():
        shutil.rmtree(stage)
    stage.mkdir()
    shutil.copy2(binary, stage / "marathon-manager.exe")
    shutil.copy2(root / "README.md", stage / "README.md")
    shutil.copy2(root / "packaging/windows/setup-desk.ps1", stage / "setup-desk.ps1")
    shutil.copy2(root / "packaging/windows/MarathonManager.cmd", stage / "MarathonManager.cmd")
    copy_pgsql(download(cache), stage / "pgsql")
    if not (stage / "pgsql/bin/postgres.exe").is_file():
        sys.exit("PostgreSQL archive did not contain pgsql/bin/postgres.exe")

    tree, components = harvest(stage)
    refs = "\n".join(f'      <ComponentRef Id="{cid}" />' for cid in components)
    shortcut_guid = uuid.uuid5(NS, "desktop-shortcut")
    wxs = f"""<?xml version="1.0" encoding="utf-8"?>
<Wix xmlns="http://schemas.microsoft.com/wix/2006/wi">
  <Product Id="*" UpgradeCode="{UPGRADE}" Name="MarathonManager" Version="{version}" Manufacturer="MarathonManager" Language="1033">
    <Package InstallerVersion="200" Compressed="yes" InstallScope="perUser" Description="MarathonManager race desk" />
    <Media Id="1" Cabinet="marathon.cab" EmbedCab="yes" />
    <Directory Id="TARGETDIR" Name="SourceDir">
      <Directory Id="LocalAppDataFolder" Name="AppData">
{tree}
      </Directory>
      <Directory Id="DesktopFolder" Name="Desktop" />
    </Directory>
    <DirectoryRef Id="INSTALLDIR">
      <Component Id="DesktopShortcut" Guid="{shortcut_guid}" Win64="yes">
        <Shortcut Id="DesktopShortcut" Directory="DesktopFolder" Name="MarathonManager" Target="[INSTALLDIR]MarathonManager.cmd" WorkingDirectory="INSTALLDIR" Icon="AppIcon" />
        <RegistryValue Root="HKCU" Key="Software\\MarathonManager" Name="installed" Type="integer" Value="1" KeyPath="yes" />
      </Component>
    </DirectoryRef>
    <Icon Id="AppIcon" SourceFile="{escape((stage / "marathon-manager.exe").as_posix())}" />
    <Feature Id="Default" Title="MarathonManager" Level="1">
{refs}
      <ComponentRef Id="DesktopShortcut" />
    </Feature>
  </Product>
</Wix>
"""
    wxs_path = stage / "marathon-manager.wxs"
    wxs_path.write_text(wxs)
    subprocess.run(["wixl", "-a", "x64", "-o", str(output), str(wxs_path)], check=True)
    print(f"Wrote {output}")


if __name__ == "__main__":
    main()
