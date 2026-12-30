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
installer=$(curl -q -fsSL --proto '=https' --proto-redir '=https' https://batchrouter.github.io/DiskWiz/install.sh) && [ -n "$installer" ] && sh -c "$installer" sh v0.4.0
```

The commands install v0.4.0 and verify the downloaded archives. The Windows location and shortcut below apply to the standalone installer.

<details>
<summary>Standalone Windows installer and app locations</summary>

Download and run the standalone Windows installer from a folder where you can save the script. [Read the installer](https://batchrouter.github.io/DiskWiz/install.ps1).

```powershell
Invoke-WebRequest 'https://batchrouter.github.io/DiskWiz/install.ps1' -UseBasicParsing -OutFile install.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1 v0.4.0
```

The Windows installer uses `%LOCALAPPDATA%\DiskWiz` and creates a Start Menu shortcut. Linux and macOS put both commands in `${XDG_BIN_HOME:-$HOME/.local/bin}`. The macOS installer places `DiskWiz.app` in `~/Applications`. Add the CLI directory to `PATH` and run `dwz --version` to verify it. Use `dwz desktop`, the Start Menu shortcut, or the macOS app bundle to launch the desktop editor. The Linux GUI needs OpenGL and an X11 or Wayland desktop session.

</details>

### Downloads

These downloads are for [DiskWiz 0.4.0](https://github.com/BatchRouter/DiskWiz/releases/tag/v0.4.0). For the latest published build, see [Releases](https://github.com/BatchRouter/DiskWiz/releases/latest).

| System | Installer | Without installing |
| --- | --- | --- |
| Every system, with [ExeWiz](https://github.com/BatchRouter/ExeWiz) | [DiskWiz-Setup.ewz](https://github.com/BatchRouter/DiskWiz/releases/download/v0.4.0/DiskWiz-Setup.ewz) |  |
| Windows x64 | [Setup](https://github.com/BatchRouter/DiskWiz/releases/download/v0.4.0/diskwiz-windows-x64-setup.exe) | [ZIP](https://github.com/BatchRouter/DiskWiz/releases/download/v0.4.0/diskwiz-0.4.0-x86_64-pc-windows-msvc.zip) |
| Windows ARM64 | [Setup](https://github.com/BatchRouter/DiskWiz/releases/download/v0.4.0/diskwiz-windows-arm64-setup.exe) | [ZIP](https://github.com/BatchRouter/DiskWiz/releases/download/v0.4.0/diskwiz-0.4.0-aarch64-pc-windows-msvc.zip) |
| macOS 11 or later | [Disk image](https://github.com/BatchRouter/DiskWiz/releases/download/v0.4.0/diskwiz-macos-universal.dmg), [Package](https://github.com/BatchRouter/DiskWiz/releases/download/v0.4.0/diskwiz-macos-universal.pkg) | [Apple silicon](https://github.com/BatchRouter/DiskWiz/releases/download/v0.4.0/diskwiz-0.4.0-aarch64-apple-darwin.tar.gz), [Intel](https://github.com/BatchRouter/DiskWiz/releases/download/v0.4.0/diskwiz-0.4.0-x86_64-apple-darwin.tar.gz) |
| Linux x64 | [DEB](https://github.com/BatchRouter/DiskWiz/releases/download/v0.4.0/diskwiz-linux-x64.deb), [RPM](https://github.com/BatchRouter/DiskWiz/releases/download/v0.4.0/diskwiz-linux-x64.rpm) | [AppImage](https://github.com/BatchRouter/DiskWiz/releases/download/v0.4.0/diskwiz-linux-x64.AppImage), [tar.gz](https://github.com/BatchRouter/DiskWiz/releases/download/v0.4.0/diskwiz-0.4.0-x86_64-unknown-linux-gnu.tar.gz) |
| Linux ARM64 | [DEB](https://github.com/BatchRouter/DiskWiz/releases/download/v0.4.0/diskwiz-linux-arm64.deb), [RPM](https://github.com/BatchRouter/DiskWiz/releases/download/v0.4.0/diskwiz-linux-arm64.rpm) | [AppImage](https://github.com/BatchRouter/DiskWiz/releases/download/v0.4.0/diskwiz-linux-arm64.AppImage), [tar.gz](https://github.com/BatchRouter/DiskWiz/releases/download/v0.4.0/diskwiz-0.4.0-aarch64-unknown-linux-gnu.tar.gz) |

The Windows setup, DEB and RPM put DiskWiz in the app menu and `dwz` on your `PATH`. On macOS every file has the app, and the package also puts the commands on your `PATH`. [SHA256SUMS](https://github.com/BatchRouter/DiskWiz/releases/download/v0.4.0/SHA256SUMS) lists the checksum of every file. The programs are not signed by Microsoft or Apple, so your system can warn when you open one. On Linux you need glibc 2.35 or later and OpenGL.

[Website](https://batchrouter.github.io/DiskWiz/) · [Downloads](https://github.com/BatchRouter/DiskWiz/releases) · [Docs](https://batchrouter.github.io/DocWiz/diskwiz/) · [Contribute](CONTRIBUTING.md)

![DiskWiz showing two planned partitions and unallocated space on a GPT image](docs/assets/app-preview.png)

Before and after planning two partitions in a 512 MiB sample image.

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
dwz inspect demo.img --json
```

## Features

In builds with DesignWiz 0.9 or later, settings groups have borders by default. To hide them in DiskWiz and other compatible Wiz apps, turn off **Show settings borders** in [ShellWiz](https://batchrouter.github.io/ShellWiz/) under **Themes**.

Both editors follow the palette selected in [ShellWiz](https://github.com/BatchRouter/ShellWiz) under **Personalization → Themes**. Changes apply while the app is open. Without a shared preference, or with **Use each app’s original colors** enabled, DiskWiz uses its own palette.

- Inspect drives by model, connection and media type when the OS provides them. Selecting a partition shows its sector range, why it is protected and what blocks growth to its right. **Expand map** makes small regions easier to select. Expanded widths are illustrative.
- Try creating, deleting or resizing partitions in memory. **Compare** aligns the original and planned layouts. Review the history, undo with Ctrl+Z, redo with Ctrl+Shift+Z or Ctrl+Y, or export the plan as JSON. Use Command on macOS. A new edit clears redo.
- Use **Open image** (Ctrl+O) to inspect a local IMG or VHDX file without mounting it. Close with Ctrl+W and reopen to refresh the snapshot. Closing a draft asks for confirmation.
- Select **New image** to start a blank GPT draft. Drag the boundary or enter a size. Review the destination, exact size, partitions and available space before writing. The new image contains the layout only. DiskWiz does not format filesystems or copy files from physical drives.
- Select **Open BootWiz** on a physical drive to launch [BootWiz](https://github.com/BatchRouter/BootWiz) or open its installation page. DiskWiz sends no drive selection to BootWiz. On Windows, launch BootWiz separately if DiskWiz cannot verify standard account permissions.

[Example drive and protection details](docs/assets/drive-details.png) · [Resize preview](docs/assets/resize.png) · [Terminal controls](docs/terminal.md)

### Review a drive plan

In the desktop editor, right-click a drive in the list or choose **Physical drive** to copy its ID or open BootWiz separately. Right-click a partition or an unallocated area to see the actions for that selection. The same actions are available from the region controls. Select a partition and check the reported mount points, offset and protection reason before queuing an edit.

Choose **Review…** to replay the pending changes in order, including the original sizes and exact byte offsets. **Done** closes the review and keeps the draft. **Export changes** saves the plan as JSON. You can model deleting a mounted or protected partition only after acknowledging the warning in the desktop planner. The exported operation is called `delete_protected`. Treat plans as review documents. Older versions can reject a draft containing this operation. Windows boot, system and write-protected partitions stay blocked.

To try the desktop editor with a sample drive, set `DISKWIZ_SAMPLE=1` for one run and open `dwz desktop`. The app shows a sample plan, skips automatic drive discovery and keeps draft recovery off for that session. Close the sample and clear the variable to return to the ordinary inventory.

### Safety and recovery

Physical drives and opened images are read-only in DiskWiz. There is no command to apply a plan to them. Refresh after changing a drive. A failed refresh disables physical editing until the drive can be confirmed. In inventory JSON, `read_only` also disables planning when set. A value of `false` never authorizes disk writes.

Inspection supports raw GPT images with 512-byte or 4 KiB sectors, primary MBR partitions (512-byte sectors for raw MBR), and fixed or dynamic VHDX. It rejects extended MBR, differencing disks and VHDX logs that need replay. It reads partition metadata and the mappings needed to reach it. This does not check filesystem contents or the health of every data block.

Output requires a new filename. DiskWiz checks free space for the full image and stops if space cannot be confirmed. It syncs the temporary file, checks its length and protective MBR, and verifies both GPT headers, partition arrays and checksums against the plan before publishing. If a destination already exists or the filesystem cannot safely publish without replacing a file, the save fails.

The desktop app saves drafts locally in `DiskWiz/drafts-v1.json` under `%LOCALAPPDATA%` on Windows, `~/Library/Application Support` on macOS or `${XDG_STATE_HOME:-$HOME/.local/state}` on Linux. Recovery includes the operation queue and original layout for physical plans, including labels and mount points. It omits opened images, redo history, output paths and confirmations. Limits are 32 drafts, 4,096 operations in total and 1 MiB.

**Restore** reopens plans for review. Physical plans require a matching inventory. On Windows, recovery compares hashed device and partition identifiers. Drafts created before 0.4.0 may no longer match when the current snapshot reports additional identity or protection details. Windows drafts can contain device and partition fingerprints. Drafts created before 0.4.0 can stay unmatched if Windows now reports identity or protection details that were missing before. Check the drive yourself because identical removable devices can share the same reported information. DiskWiz does not compare serial numbers when restoring. Unmatched plans stay saved. **Later** keeps saved drafts and pauses autosave for the session. A second window cannot overwrite another window’s recovery file.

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
