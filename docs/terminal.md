# DiskWiz terminal editor

Run `dwz` in a terminal or use `dwz tui` explicitly. Run `dwz desktop` for the desktop editor. `diskwiz` launches the desktop editor, and both names accept `list`, `inspect`, `plan`, and `create-image` for scripts. With redirected input or output, bare `dwz` prints command help.

## Desktop and terminal planning

The desktop now offers a drive menu, partition menus and a **Review…** dialog for physical drive plans. The terminal keeps its existing keyboard editor and its protection checks. In either editor, you can export a plan. The desktop can include a separate `delete_protected` preview after you acknowledge the warning. Physical drives stay read-only. Use an image draft if you want to produce a new GPT file.

To explore a synthetic layout without loading physical inventory or reopening saved drafts, run `DISKWIZ_SAMPLE=1 dwz desktop` on macOS or Linux. In PowerShell, set `$env:DISKWIZ_SAMPLE='1'`, run `dwz desktop` and remove the variable with `Remove-Item Env:DISKWIZ_SAMPLE` after closing the preview.

The **Sample layout** menu still lets you copy the sample ID. **Open BootWiz** is disabled in this mode. Refresh stays in the sample. The environment variable applies to the desktop only.

## Desktop workflows in the terminal

| What you can do | Terminal keys |
| --- | --- |
| Refresh physical drives and read inventory notes | `F5` or `f` refreshes drives. `i` opens inventory notes. |
| Switch between physical disks and image drafts | `1` opens Drives. Use ↑ or ↓ and press Enter to open Regions. |
| View the proportional map, partition table, and region details | Use `2` for the map and regions, or `3` for exact start, sector, size, filesystem, mount, and protection details. Reserved and unmapped areas appear in the region list. |
| Start a blank GPT image plan | `n` opens a draft size form. Use bytes, MiB, or GiB. |
| Inspect an existing image | `o` opens a local IMG or VHDX file read-only. Reopen to see changes to the source file. |
| Queue a partition creation | Select unallocated space and press `c`. Enter a name if desired, then set the size. |
| Queue a resize or deletion | Select an unmounted, unprotected partition. `r` opens the boundary editor. `d` asks for confirmation before queuing deletion. |
| Review and undo queued operations | `4` opens Queue. `u` or Ctrl+Z undoes the last operation. Shift+U or Ctrl+Y redoes it. Editing clears the redo list. If the drive changes or disconnects, undo the queue or refresh with the original drive attached. |
| Export a plan | `e` saves the projected layout and operation list to a new JSON file. |
| Write a GPT image | Select an image draft and press `w`. Enter a new image path and confirm with `y`. |
| Change display and draft defaults | `s` or Ctrl+, opens searchable Settings. Toggle map labels or set the default image capacity for the current session. Ctrl+F focuses search. |

Use Tab and Shift+Tab to switch views. Arrow keys, Page Up, Page Down, Home, and End move or scroll in the active view. Forms accept paste. Ctrl+U clears a field, Tab moves between fields, and Enter submits. Escape closes a dialog. Press `v` for the full status message, `?` for help, or `q` to quit. DiskWiz asks before discarding queued changes and waits for an active image write to finish.

At wider sizes the editor shows drives, regions, details, and the queue together. Compact terminals show the selected view. The editor displays a resize prompt below 36 columns or 12 rows. Standard packages follow the shared ShellWiz palette and support the `NO_COLOR` environment variable.

Physical drives and opened images are read-only. Terminal drafts live in memory until you quit. Automatic draft recovery is available in the desktop app. Export and image creation require new regular files. DiskWiz checks free space and verifies both GPT copies before publishing a new image. The image contains partition boundaries without filesystems or copied data.
