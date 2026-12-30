use super::{Inventory, PartitionTable, finalize_inventory};
use crate::DiskWizError;

#[cfg(target_os = "windows")]
pub(super) fn read() -> Result<Inventory, DiskWizError> {
    run_script(include_str!("windows_inventory.ps1"))
}

#[cfg(target_os = "windows")]
fn run_script(script: &str) -> Result<Inventory, DiskWizError> {
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let system = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|root| root.is_absolute())
        .ok_or_else(|| DiskWizError::new("Cannot locate Windows PowerShell."))?
        .join("System32");
    let home = system.join("WindowsPowerShell/v1.0");
    let script = format!("{}\n{script}", include_str!("token.ps1"));
    let output = super::run(
        Command::new(home.join("powershell.exe"))
            .current_dir(system)
            .env("PSModulePath", home.join("Modules"))
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &script,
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
    for disk in &mut inventory.disks {
        if crate::plan::is_whole_device_volume(disk) {
            disk.read_only = true;
            disk.partitions[0].protection_reason =
                Some("This volume spans the entire drive.".into());
            inventory.warnings.push(format!(
                "Windows reports {} as a whole-device volume. DiskWiz shows it read-only.",
                disk.id
            ));
        } else if disk.table == PartitionTable::Unknown && !disk.partitions.is_empty() {
            disk.read_only = true;
        }
    }
    finalize_inventory(&mut inventory);
    Ok(inventory)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Operation, Plan};

    #[test]
    fn whole_device_mbr_volumes_are_visible_for_inspection_only() {
        let report = parse(
            br#"{
            "disks": [{
                "id": "disk-9", "name": "Synthetic", "size_bytes": 16777216,
                "logical_sector_size": 512, "table": "mbr", "read_only": false,
                "partitions": [{
                    "id": "p1", "name": "Volume", "start_bytes": 0, "size_bytes": 16777216,
                    "filesystem": "FAT", "mount_points": [], "protected": false
                }]
            }], "warnings": []
        }"#,
        )
        .unwrap();
        let disk = &report.disks[0];
        assert_eq!(disk.table, PartitionTable::Mbr);
        assert!(disk.read_only && disk.partitions[0].protected);
        assert!(
            disk.partitions[0]
                .protection_reason
                .as_deref()
                .unwrap()
                .contains("entire drive")
        );
        assert!(
            report
                .warnings
                .iter()
                .any(|message| message.contains("disk-9"))
        );
        let mut plan = Plan::new(disk.clone()).unwrap();
        assert!(plan.usable_extent().is_none());
        assert!(plan.free_extents().is_empty());
        for operation in [
            Operation::Create {
                start_bytes: 1048576,
                size_bytes: 512,
                name: "test".into(),
            },
            Operation::Delete {
                partition_id: "p1".into(),
            },
            Operation::Resize {
                partition_id: "p1".into(),
                size_bytes: 512,
            },
        ] {
            assert!(plan.stage(operation).is_err());
        }
        assert!(plan.operations().is_empty());
        let export: serde_json::Value = serde_json::from_str(&plan.export_json().unwrap()).unwrap();
        assert_eq!(export["target"], "physical");
        assert_eq!(export["projected"], serde_json::to_value(disk).unwrap());

        let mut invalid = disk.clone();
        invalid.read_only = false;
        assert!(Plan::new(invalid).is_err());
        let mut invalid = disk.clone();
        invalid.partitions[0].protected = false;
        assert!(Plan::new(invalid).is_err());
        let mut invalid = disk.clone();
        invalid.partitions[0].size_bytes -= 512;
        assert!(Plan::new(invalid).is_err());
        let mut invalid = disk.clone();
        invalid.table = PartitionTable::Gpt;
        assert!(Plan::new(invalid).is_err());
    }

    #[test]
    fn large_windows_offsets_round_trip_and_mounted_partitions_are_protected() {
        let report = parse(include_bytes!("../../tests/fixtures/windows-storage.json")).unwrap();
        let disk = &report.disks[0];
        assert_eq!(disk.size_bytes, 9_007_199_254_740_992);
        assert_eq!(disk.partitions[1].start_bytes, 1_099_511_627_776);
        assert!(disk.partitions[0].protected);
        assert!(disk.partitions[1].protected);
        assert_eq!(
            disk.partitions[1].protection_reason.as_deref(),
            Some(r"Mounted at Z:\.")
        );
    }

    #[test]
    fn old_inventory_json_does_not_gain_empty_metadata_fields() {
        let json = include_bytes!("../../tests/fixtures/windows-storage.json");
        let report: Inventory = serde_json::from_slice(json).unwrap();
        assert_eq!(
            serde_json::to_value(report).unwrap(),
            serde_json::from_slice::<serde_json::Value>(json).unwrap()
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_extended_mbr_retains_logical_partitions_without_inferring_free_space() {
        let report = run_script(concat!(
            r#"
function Get-Disk {
    [pscustomobject]@{
        Number=8; PartitionStyle='MBR'; Size=33554432; LogicalSectorSize=512; NumberOfPartitions=3
    }
}
function Get-PhysicalDisk {}
function Get-CimInstance {}
function Get-Volume { process {} }
function Get-Partition {
    [pscustomobject]@{ PartitionNumber=1; MbrType=15; Offset=1048576; Size=16777216 }
    [pscustomobject]@{ PartitionNumber=5; MbrType=7; Offset=2097152; Size=1048576; DriveLetter='Z' }
    [pscustomobject]@{ PartitionNumber=6; MbrType=7; Offset=4194304; Size=1048576 }
}
"#,
            include_str!("windows_inventory.ps1")
        ))
        .unwrap();
        let disk = &report.disks[0];
        assert!(disk.read_only);
        assert_eq!(disk.table, PartitionTable::Unknown);
        assert!(report.warnings[0].contains("extended MBR"));
        assert_eq!(disk.partitions.len(), 2);
        assert_eq!(disk.partitions[0].id, "disk-8-partition-5");
        assert_eq!(disk.partitions[0].mount_points, [r"Z:\"]);
        assert!(disk.partitions[0].protected);
        assert!(!disk.partitions[1].protected);
        let plan = Plan::new(disk.clone()).unwrap();
        assert!(plan.usable_extent().is_none());
        assert!(plan.free_extents().is_empty());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn storage_provider_requires_unambiguous_identity_and_complete_layouts() {
        // Shadow the storage cmdlets so no real disks or privileged queries are involved.
        let report = run_script(concat!(r#"
function Get-Disk {
    foreach ($n in 1..4) {
        [pscustomobject]@{
            Number=$n; UniqueId="private-$n"; Path="private-path-$n"; FriendlyName="Label $n"; Model=" Model $n "
            PartitionStyle='GPT'; Size=16777216; LogicalSectorSize=512; BusType='USB'
            NumberOfPartitions=if ($n -eq 1) { 2 } elseif ($n -eq 2) { 3 } else { 0 }
        }
    }
}
function Get-PhysicalDisk {
    foreach ($n in 4,3,2,2,1) {
        [pscustomobject]@{
            DeviceId=1; UniqueId="private-$n"; Size=16777216; MediaType=if ($n -eq 1) { 'HDD' } else { 'SSD' }
            BusType=if ($n -eq 3) { 'NVMe' } else { 'USB' }
        }
    }
}
function Get-Partition {
    param($Disk)
    if (!$Disk.Path) { throw 'Expected the original CIM disk' }
    foreach ($n in 1..2) {
        [pscustomobject]@{
            PartitionNumber=$n; Type='Basic'; GptType='ebd0a0a2-b9e5-4433-87c0-68b6b72699c7'
            AccessPaths=@("\\?\Volume{test-$n}\"); Offset=1048576*$n; Size=1048576
        }
    }
}
function Get-Volume { process {} }
function Get-CimInstance {
    [pscustomobject]@{ DeviceID='\\?\Volume{test-1}\'; ProtectionStatus=0; ConversionStatus=1 }
}
"#, include_str!("windows_inventory.ps1"))).unwrap();
        let disk = &report.disks[0];
        assert_eq!(disk.name, "Label 1");
        assert_eq!(disk.device_token.as_ref().unwrap().len(), 64);
        assert_ne!(disk.device_token, report.disks[1].device_token);
        assert_eq!(
            disk.partitions[0].partition_token.as_ref().unwrap().len(),
            64
        );
        assert_ne!(
            disk.partitions[0].partition_token,
            disk.partitions[1].partition_token
        );
        assert_eq!(disk.model.as_deref(), Some("Model 1"));
        assert_eq!(disk.bus.as_deref(), Some("USB"));
        assert_eq!(disk.media_type.as_deref(), Some("HDD"));
        assert!(!disk.read_only);
        assert!(disk.partitions[0].protected);
        assert!(
            disk.partitions[0]
                .protection_reason
                .as_deref()
                .unwrap()
                .contains("BitLocker")
        );
        assert!(!disk.partitions[1].protected);
        assert!(disk.partitions[1].protection_reason.is_none());
        assert!(report.disks[1].media_type.is_none());
        assert!(report.disks[1].read_only);
        assert_eq!(report.disks[1].table, PartitionTable::Unknown);
        assert!(report.disks[2].media_type.is_none());
        assert_eq!(report.disks[3].media_type.as_deref(), Some("SSD"));
        assert!(!serde_json::to_string(&report).unwrap().contains("private-"));
    }

    #[test]
    fn a_refused_drive_query_asks_for_administrator_rights() {
        let denied = DiskWizError::new("CategoryInfo : PermissionDenied: (MSFT_Disk) [Get-Disk]");
        assert!(explain(denied).to_string().contains("administrator"));
        let other = explain(DiskWizError::new("Invalid class"));
        assert_eq!(other.to_string(), "Invalid class");
    }
}
