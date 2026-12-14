# DiskWiz

Inspect disk layouts, plan GPT partition changes, and create new disk images. DiskWiz is an open-source desktop app and CLI from [BatchRouter](https://batchrouter.com).

[Product site](https://batchrouter.github.io/DiskWiz/) · [Downloads](https://github.com/BatchRouter/DiskWiz/releases) · [Documentation](https://batchrouter.github.io/DocWiz/diskwiz/)

## Install

Download your installer or portable package from the [v0.1.0 release](https://github.com/BatchRouter/DiskWiz/releases/tag/v0.1.0). Run the installer from its download directory.

| Platform | Shell | Command |
| --- | --- | --- |
| Windows x64 | PowerShell | `./install.ps1 v0.1.0` |
| Linux x64 | POSIX shell | `sh ./install.sh v0.1.0` |
| macOS Intel or Apple Silicon | POSIX shell | `sh ./install.sh v0.1.0` |

The Windows installer uses `%LOCALAPPDATA%\DiskWiz` and creates a Start Menu shortcut. Linux and macOS put the CLI entry in `${XDG_BIN_HOME:-$HOME/.local/bin}`. The macOS installer places `DiskWiz.app` in `~/Applications`. Add the CLI directory to `PATH` and run `diskwiz --version` to verify it. Launch the desktop app with `diskwiz` or open the app bundle on macOS. The Linux GUI needs OpenGL and an X11 or Wayland desktop session.

## Quick start

List the disks your operating system exposes.

```sh
diskwiz list
diskwiz list --json
```

In the desktop app, select a detected disk to see its partition layout or start a blank GPT image plan. To try the workflow from a terminal, save the following as `operations.json` in a scratch directory.

```json
[{"kind":"create","start_bytes":1048576,"size_bytes":8388608,"name":"Data"}]
```

Preview an 8 MiB partition inside a 32 MiB disk image. The second command writes the image to a new file.

```sh
diskwiz plan --image-size 33554432 --operations operations.json
diskwiz create-image --output demo.img --image-size 33554432 --operations operations.json
```

## Features

The desktop app follows the palette selected in [ShellWiz](https://github.com/BatchRouter/ShellWiz) under **Personalization → Themes**. Changes apply while the app is open. Without a shared preference, or with **Use each app’s original colors** enabled, DiskWiz uses its own palette.

- Inspect detected disks and partition layout with read-only disk inventory.
- Stage GPT partition create, delete, and resize operations in a plan. The desktop editor can undo staged changes and export them as JSON.
- Validate a plan and create a fresh GPT image file. DiskWiz preserves existing files and opens physical disk layouts in read-only mode. New partitions contain space for a filesystem.

The [DiskWiz guide](https://batchrouter.github.io/DocWiz/diskwiz/) covers CLI syntax and platform behavior.

## Research and benchmarks

The quick start produced a 33,554,432-byte file with a valid GPT signature. The plan placed the 8 MiB data partition at byte 1,048,576. Run the test suite to verify the planner, alignment checks, and disk-image output on your platform.

## Build from source

Use stable Rust and your platform's native build tools. The [native release workflow](.github/workflows/native-release.yml) lists the Mesa, X11, and Wayland packages used by the Ubuntu desktop build. Build and verify from this repository.

```sh
cargo build --locked --release
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

For a CLI-only binary, run `cargo build --locked --release --no-default-features`.

## The Wiz family

DiskWiz shows how disks are partitioned. [SpaceWiz](https://github.com/BatchRouter/SpaceWiz) shows how files and folders take up space. Browse the [StartWiz catalog](https://batchrouter.github.io/StartWiz/) or build the tools with the [CoreWiz workspace](https://github.com/BatchRouter/CoreWiz).

## License

[Apache License 2.0](LICENSE).
