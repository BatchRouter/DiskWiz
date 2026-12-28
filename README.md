<p align="center"><img src=".github/wiz-mark.svg" width="96" height="96" alt=""></p>
<h1 align="center">DiskWiz</h1>
<p align="center">See how your disks are laid out, then try partition changes in a fresh GPT image.</p>

## Install

**[Download the universal installer for DiskWiz (.ewz)](https://github.com/BatchRouter/StartWiz/releases/latest/download/StartWiz-Setup.ewz)**

Windows, macOS and Linux, on x64 and ARM64.

Open the file with [ExeWiz](https://batchrouter.github.io/ExeWiz/). In StartWiz, tick DiskWiz and choose Install. You can also use a native download below. [Installer SHA-256 checksums](https://github.com/BatchRouter/StartWiz/releases/latest/download/SHA256SUMS)


---

**Windows x64 · PowerShell with [Scoop](https://scoop.sh/)**

```powershell
scoop install https://raw.githubusercontent.com/BatchRouter/StartWiz/main/bucket/diskwiz.json
```

**macOS and Linux · Terminal**

```sh
installer=$(curl -q -fsSL --proto '=https' --proto-redir '=https' https://batchrouter.github.io/DiskWiz/install.sh) && [ -n "$installer" ] && sh -c "$installer" sh v0.2.1
```

The commands install v0.2.1 and verify the downloaded archives. The Windows location and shortcut below apply to the standalone installer.

<details>
<summary>Standalone Windows installer and app locations</summary>

Download and run the standalone Windows installer from a folder where you can save the script. [Read the installer](https://batchrouter.github.io/DiskWiz/install.ps1).

```powershell
Invoke-WebRequest 'https://batchrouter.github.io/DiskWiz/install.ps1' -UseBasicParsing -OutFile install.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1 v0.2.1
```

The Windows installer uses `%LOCALAPPDATA%\DiskWiz` and creates a Start Menu shortcut. Linux and macOS put both commands in `${XDG_BIN_HOME:-$HOME/.local/bin}`. The macOS installer places `DiskWiz.app` in `~/Applications`. Add the CLI directory to `PATH` and run `dwz --version` to verify it. Use `dwz desktop`, the Start Menu shortcut, or the macOS app bundle to launch the desktop editor. The Linux GUI needs OpenGL and an X11 or Wayland desktop session.

</details>

### Downloads

The table lists the files for [DiskWiz 0.2.2](https://github.com/BatchRouter/DiskWiz/releases/tag/v0.2.2). Until it is published, use the [latest stable release](https://github.com/BatchRouter/DiskWiz/releases/latest) or the pinned installer commands above.

| System | Installer | Without installing |
| --- | --- | --- |
| Every system, with [ExeWiz](https://github.com/BatchRouter/ExeWiz) | [DiskWiz-Setup.ewz](https://github.com/BatchRouter/DiskWiz/releases/download/v0.2.2/DiskWiz-Setup.ewz) |  |
| Windows x64 | [Setup](https://github.com/BatchRouter/DiskWiz/releases/download/v0.2.2/diskwiz-windows-x64-setup.exe) | [ZIP](https://github.com/BatchRouter/DiskWiz/releases/download/v0.2.2/diskwiz-0.2.2-x86_64-pc-windows-msvc.zip) |
| Windows ARM64 | [Setup](https://github.com/BatchRouter/DiskWiz/releases/download/v0.2.2/diskwiz-windows-arm64-setup.exe) | [ZIP](https://github.com/BatchRouter/DiskWiz/releases/download/v0.2.2/diskwiz-0.2.2-aarch64-pc-windows-msvc.zip) |
| macOS 11 or later | [Disk image](https://github.com/BatchRouter/DiskWiz/releases/download/v0.2.2/diskwiz-macos-universal.dmg), [Package](https://github.com/BatchRouter/DiskWiz/releases/download/v0.2.2/diskwiz-macos-universal.pkg) | [Apple silicon](https://github.com/BatchRouter/DiskWiz/releases/download/v0.2.2/diskwiz-0.2.2-aarch64-apple-darwin.tar.gz), [Intel](https://github.com/BatchRouter/DiskWiz/releases/download/v0.2.2/diskwiz-0.2.2-x86_64-apple-darwin.tar.gz) |
| Linux x64 | [DEB](https://github.com/BatchRouter/DiskWiz/releases/download/v0.2.2/diskwiz-linux-x64.deb), [RPM](https://github.com/BatchRouter/DiskWiz/releases/download/v0.2.2/diskwiz-linux-x64.rpm) | [AppImage](https://github.com/BatchRouter/DiskWiz/releases/download/v0.2.2/diskwiz-linux-x64.AppImage), [tar.gz](https://github.com/BatchRouter/DiskWiz/releases/download/v0.2.2/diskwiz-0.2.2-x86_64-unknown-linux-gnu.tar.gz) |
| Linux ARM64 | [DEB](https://github.com/BatchRouter/DiskWiz/releases/download/v0.2.2/diskwiz-linux-arm64.deb), [RPM](https://github.com/BatchRouter/DiskWiz/releases/download/v0.2.2/diskwiz-linux-arm64.rpm) | [AppImage](https://github.com/BatchRouter/DiskWiz/releases/download/v0.2.2/diskwiz-linux-arm64.AppImage), [tar.gz](https://github.com/BatchRouter/DiskWiz/releases/download/v0.2.2/diskwiz-0.2.2-aarch64-unknown-linux-gnu.tar.gz) |

The Windows setup, DEB and RPM put DiskWiz in the app menu and `dwz` on your `PATH`. On macOS every file has the app, and the package also puts the commands on your `PATH`. [SHA256SUMS](https://github.com/BatchRouter/DiskWiz/releases/download/v0.2.2/SHA256SUMS) lists the checksum of every file. The programs are not signed by Microsoft or Apple, so your system can warn when you open one. On Linux you need glibc 2.35 or later and OpenGL.

[Website](https://batchrouter.github.io/DiskWiz/) · [Downloads](https://github.com/BatchRouter/DiskWiz/releases) · [Docs](https://batchrouter.github.io/DocWiz/diskwiz/) · [Contribute](CONTRIBUTING.md)

![DiskWiz showing two planned partitions and unallocated space on a GPT image](docs/assets/app-preview.png)

Partition plan for a sample 512 MiB image.

## Quick start

Launch the terminal editor and open its keyboard help with `?`.

```sh
dwz
```

Press `1` to choose a physical drive or `n` to start a blank image. Use `2` to select an unallocated region, then `c` to queue a partition. From the image draft, `w` writes the planned GPT layout to a new file. [Terminal controls and desktop equivalents](docs/terminal.md)

Use `dwz tui` to request the terminal editor explicitly, or `dwz desktop` for the desktop editor. Running `diskwiz` still opens the desktop editor. Both command names support the same scripted subcommands.

```sh
dwz list
dwz list --json
```

On Windows, listing drives can need administrator rights. DiskWiz says so when Windows refuses the request.

For a scripted example, save the following as `operations.json` in a scratch directory.

```json
[{"kind":"create","start_bytes":1048576,"size_bytes":8388608,"name":"Data"}]
```

Preview an 8 MiB partition inside a 32 MiB disk image. The second command writes the image to a new file.

```sh
dwz plan --image-size 33554432 --operations operations.json
dwz create-image --output demo.img --image-size 33554432 --operations operations.json
```

## Features

Both editors follow the palette selected in [ShellWiz](https://github.com/BatchRouter/ShellWiz) under **Personalization → Themes**. Changes apply while the app is open. Without a shared preference, or with **Use each app’s original colors** enabled, DiskWiz uses its own palette.

- Inspect physical drives in read-only mode. Select a region in the desktop map or click anywhere in its table row to see its size, sector range and protection status.
- Stage GPT partition create, delete, and resize operations in a plan. Both editors can undo staged changes and export them as JSON.
- Select **New image** to start a blank GPT draft. Before writing, review the destination, exact image size and partition count. The image contains the layout only. DiskWiz does not format filesystems or copy data from physical drives.
- Save images and JSON plans under new names. If the destination already exists or the filesystem cannot safely publish a new file without replacing another one, DiskWiz stops the save.
- Select **Open BootWiz** on a physical drive to launch [BootWiz](https://github.com/BatchRouter/BootWiz) or open its installation page. DiskWiz does not pass the selected drive or issue a USB write.

The [DiskWiz guide](https://batchrouter.github.io/DocWiz/diskwiz/) covers CLI syntax and platform behavior.

## Research and benchmarks

The quick start produced a 33,554,432-byte file with a valid GPT signature. The plan placed the 8 MiB data partition at byte 1,048,576. Run the test suite to verify the planner, alignment checks, and disk-image output on your platform.

## Build from source

Use stable Rust and your platform's native build tools. [BuildWiz](https://github.com/BatchRouter/BuildWiz/blob/main/scripts/app.py) lists the Mesa, X11, and Wayland packages used by the Ubuntu desktop build as `LINUX_BUILD`. Build and verify from this repository.

```sh
cargo build --locked --release
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

To build both commands with the TUI and scripted subcommands, with no GUI dependencies, run `cargo build --locked --release --no-default-features`.

To see changes in the window while you write them, use [live mode](https://github.com/BatchRouter/CoreWiz/blob/dev/AI/instructions/live.md) from CoreWiz.

## The Wiz family

DiskWiz shows how disks are partitioned. [SpaceWiz](https://github.com/BatchRouter/SpaceWiz) shows how files and folders take up space. Browse the [StartWiz catalog](https://batchrouter.github.io/StartWiz/) or build the tools with the [CoreWiz workspace](https://github.com/BatchRouter/CoreWiz).

## License

[Apache License 2.0](LICENSE).
