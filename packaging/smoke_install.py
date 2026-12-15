"""Exercise the native installer against local copies of the release downloads."""

import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from release import BINARY, CHECKSUMS, COMMANDS, PRODUCT, ROOT, TARGETS, archive_executable, binary_name, checked_contents, checksum_manifest, manifest_version, sha256sum


SHELL_DOWNLOAD = """#!/bin/sh
set -eu
while [ "$1" != --output ]; do shift; done
shift
case "$2" in
    "$WIZ_RELEASE_URL/"*) cp "$WIZ_RELEASE_FILES/${2##*/}" "$1" ;;
    *) exit 2 ;;
esac
"""

POWERSHELL_DOWNLOAD = r"""
$ErrorActionPreference = 'Stop'
function curl.exe {
    $location = $args[-1]
    if (!$location.StartsWith($env:WIZ_RELEASE_URL + '/')) { throw "Unexpected URL $location" }
    $name = ([uri] $location).Segments[-1]
    Copy-Item -LiteralPath (Join-Path $env:WIZ_RELEASE_FILES $name) -Destination $args[-2]
    $global:LASTEXITCODE = 0
}
& $env:WIZ_INSTALLER $env:WIZ_TAG
$shortcutPath = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\$env:WIZ_PRODUCT.lnk"
if (!(Test-Path -LiteralPath $shortcutPath -PathType Leaf)) { throw "Missing Start Menu shortcut $shortcutPath" }
$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut($shortcutPath)
if ($shortcut.Arguments -cne 'desktop') { throw 'The shortcut must open the desktop app' }
[IO.File]::WriteAllText($env:WIZ_SHORTCUT_TARGET, $shortcut.TargetPath)
"""


def smoke_install(archive, target):
    contents = checked_contents(archive, target)
    expected = {name: contents[archive_executable(target, name)] for name in COMMANDS}
    tag = "v" + manifest_version()
    with tempfile.TemporaryDirectory(prefix=f"{BINARY}-installer-") as temp:
        # Windows shortcuts expand 8.3 profile aliases such as RUNNER~1.
        work = Path(temp).resolve()
        downloads = work / "release files"
        downloads.mkdir()
        local_archive = downloads / archive.name
        shutil.copyfile(archive, local_archive)
        sums = downloads / CHECKSUMS
        sums.write_bytes(checksum_manifest({archive.name: sha256sum(local_archive)}))
        env = os.environ | {
            "WIZ_RELEASE_URL": f"https://github.com/BatchRouter/{PRODUCT}/releases/download/{tag}",
            "WIZ_RELEASE_FILES": str(downloads),
        }
        if "-windows-" in target:
            profile = work / "user data"
            wrapper = work / "download.ps1"
            wrapper.write_text(POWERSHELL_DOWNLOAD, encoding="ascii")
            install_dir = profile / PRODUCT
            env.update({
                "LOCALAPPDATA": str(profile), "APPDATA": str(work / "app data"), "WIZ_PRODUCT": PRODUCT,
                "WIZ_INSTALLER": str(ROOT / "scripts/install.ps1"), "WIZ_TAG": tag,
                "WIZ_SHORTCUT_TARGET": str(work / "shortcut-target.txt"),
            })
            command = ["powershell", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", str(wrapper)]
        else:
            stub = work / "curl"
            stub.write_text(SHELL_DOWNLOAD, encoding="ascii")
            stub.chmod(0o755)
            bin_dir = work / "user bin"
            env.update({"PATH": f"{work}{os.pathsep}{os.environ['PATH']}", "HOME": str(work), "XDG_BIN_HOME": str(bin_dir)})
            command = ["sh", str(ROOT / "scripts/install.sh"), tag]
            install_dir = bin_dir

        installed = {name: install_dir / binary_name(target, name) for name in COMMANDS}

        def install():
            subprocess.run(command, env=env, check=True)
            if "-windows-" in target:
                # WScript expands short names such as RUNNER~1 on hosted runners.
                target_file = Path(env["WIZ_SHORTCUT_TARGET"])
                resolved = Path(target_file.read_text(encoding="utf-8-sig"))
                target_file.unlink()
                if not resolved.is_absolute() or not resolved.samefile(installed[BINARY]):
                    raise ValueError(f"Incorrect Start Menu shortcut target: {resolved}")

        def verify():
            for name, path in installed.items():
                if path.read_bytes() != expected[name]:
                    raise ValueError(f"Missing or incorrect executable for {name}")
                version = subprocess.check_output([str(path), "--version"], env=env, text=True).strip()
                if version != f"{name} {manifest_version()}":
                    raise ValueError(f"Unexpected installed version: {version}")
                if target.endswith("-apple-darwin") and (
                    not path.is_symlink() or path.resolve() != (work / "Applications" / archive_executable(target, name)).resolve()
                ):
                    raise ValueError(f"{name} does not resolve to the installed macOS app")

        install()
        verify()
        for path in installed.values():
            path.write_bytes(b"old version")
        install()
        verify()

        local_archive.write_bytes(b"corrupt download")
        result = subprocess.run(command, env=env, capture_output=True, text=True)
        if result.returncode == 0 or f"Checksum mismatch for {archive.name}" not in result.stderr:
            raise ValueError(f"Expected a checksum failure, got {result.returncode} with {result.stderr!r}")
        verify()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", required=True, choices=TARGETS)
    parser.add_argument("archive", type=Path)
    args = parser.parse_args()
    smoke_install(args.archive, args.target)
