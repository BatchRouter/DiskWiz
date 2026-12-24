use super::{Disk, Inventory, Partition, PartitionTable, ordered};
use crate::DiskWizError;

#[cfg(target_os = "windows")]
pub(super) fn read() -> Result<Inventory, DiskWizError> {
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let executable = std::env::var_os("SystemRoot").map_or_else(
        || PathBuf::from("powershell.exe"),
        |root| PathBuf::from(root).join("System32/WindowsPowerShell/v1.0/powershell.exe"),
    );
    let output = super::run(
        Command::new(executable)
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                include_str!("windows_inventory.ps1"),
            ]),
        "Windows Storage inventory",
    )
    .map_err(explain)?;
    parse(&output)
}

/// Windows leaves the error category untranslated, so it can be matched in any language.
fn explain(error: DiskWizError) -> DiskWizError {
    if !error.to_string().contains("PermissionDenied") {
        return error;
    }
    DiskWizError::new(
        "Windows did not allow DiskWiz to read the drive list. Run DiskWiz as administrator, then refresh.",
    )
}

pub(super) fn parse(bytes: &[u8]) -> Result<Inventory, DiskWizError> {
    let mut inventory: Inventory = serde_json::from_slice(bytes).map_err(|error| {
        DiskWizError::new(format!(
            "Couldn't decode Windows Storage inventory: {error}"
        ))
    })?;
    for Disk {
        partitions,
        table,
        read_only,
        ..
    } in &mut inventory.disks
    {
        if *table == PartitionTable::Unknown && !partitions.is_empty() {
            *read_only = true;
        }
        for Partition {
            mount_points,
            protected,
            ..
        } in partitions
        {
            *protected |= !mount_points.is_empty();
        }
    }
    ordered(&mut inventory);
    Ok(inventory)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_windows_offsets_round_trip_and_mounted_partitions_are_protected() {
        let report = parse(include_bytes!("../../tests/fixtures/windows-storage.json")).unwrap();
        let disk = &report.disks[0];
        assert_eq!(disk.size_bytes, 9_007_199_254_740_992);
        assert_eq!(disk.partitions[1].start_bytes, 1_099_511_627_776);
        assert!(disk.partitions[0].protected);
        assert!(disk.partitions[1].protected);
    }

    #[test]
    fn a_refused_drive_query_asks_for_administrator_rights() {
        let denied = DiskWizError::new("CategoryInfo : PermissionDenied: (MSFT_Disk) [Get-Disk]");
        assert!(explain(denied).to_string().contains("administrator"));
        let other = explain(DiskWizError::new("Invalid class"));
        assert_eq!(other.to_string(), "Invalid class");
    }
}
