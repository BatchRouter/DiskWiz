use super::{Disk, Inventory, Partition, PartitionTable, ordered};
use crate::DiskWizError;
use serde::Deserialize;

#[cfg(target_os = "linux")]
pub(super) fn read() -> Result<Inventory, DiskWizError> {
    use std::process::Command;

    let output = super::run(
        Command::new("lsblk").env("LC_ALL", "C").args([
            "--bytes",
            "--json",
            "--paths",
            "--output",
            "NAME,TYPE,SIZE,START,LOG-SEC,MODEL,PTTYPE,PARTTYPE,PARTLABEL,FSTYPE,MOUNTPOINTS,RO",
        ]),
        "lsblk",
    )?;
    parse(&output)
}

#[derive(Deserialize)]
struct Report {
    blockdevices: Vec<Device>,
}

#[derive(Deserialize)]
struct Device {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default, deserialize_with = "number")]
    size: Option<u64>,
    #[serde(default, deserialize_with = "number")]
    start: Option<u64>,
    #[serde(rename = "log-sec", default, deserialize_with = "number")]
    logical_sector: Option<u64>,
    model: Option<String>,
    pttype: Option<String>,
    parttype: Option<String>,
    partlabel: Option<String>,
    fstype: Option<String>,
    #[serde(default)]
    mountpoints: Option<Vec<Option<String>>>,
    #[serde(default)]
    ro: bool,
    #[serde(default)]
    children: Vec<Device>,
}

fn number<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<u64>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Wire {
        Number(u64),
        Text(String),
    }

    Ok(match Option::<Wire>::deserialize(deserializer)? {
        Some(Wire::Number(value)) => Some(value),
        Some(Wire::Text(text)) => text.parse().ok(),
        None => None,
    })
}

pub(super) fn parse(bytes: &[u8]) -> Result<Inventory, DiskWizError> {
    let report: Report = serde_json::from_slice(bytes)
        .map_err(|error| DiskWizError::new(format!("Couldn't decode lsblk inventory: {error}")))?;
    let mut inventory = Inventory::default();
    for device in report
        .blockdevices
        .into_iter()
        .filter(|device| device.kind == "disk")
    {
        let table = match device.pttype.as_deref() {
            Some("gpt") => PartitionTable::Gpt,
            Some("dos") => PartitionTable::Mbr,
            _ => PartitionTable::Unknown,
        };
        let mut disk = Disk {
            id: device.name.clone(),
            name: device
                .model
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .unwrap_or(&device.name)
                .to_owned(),
            size_bytes: device.size.unwrap_or(0),
            logical_sector_size: device
                .logical_sector
                .and_then(|size| u32::try_from(size).ok())
                .unwrap_or(0),
            table,
            read_only: device.ro,
            partitions: Vec::new(),
        };

        let mut reasons = Vec::new();
        if device.ro {
            reasons.push("the drive reports write protection");
        }
        if device.is_in_use() || device.children.iter().any(|child| child.kind != "part") {
            reasons.push("the whole disk is mounted or used by LVM, RAID or encryption");
        }
        if disk.size_bytes == 0 || disk.logical_sector_size == 0 {
            reasons.push("disk size or sector size is unavailable");
        }
        for partition in device
            .children
            .into_iter()
            .filter(|child| child.kind == "part")
        {
            if is_extended(partition.parttype.as_deref()) {
                reasons.push("MBR extended partitions require a different layout model");
            }
            // Linux reports START in 512-byte units even on a native 4K disk.
            let start = partition.start.and_then(|start| start.checked_mul(512));
            if start.is_none() || partition.size.unwrap_or(0) == 0 {
                reasons.push("one or more partition offsets or sizes are unavailable");
            }
            let protected = partition.ro
                || partition.is_in_use()
                || !partition.children.is_empty()
                || protected_type(partition.parttype.as_deref(), partition.fstype.as_deref());
            disk.partitions.push(Partition {
                name: partition
                    .partlabel
                    .filter(|label| !label.is_empty())
                    .unwrap_or_else(|| partition.name.clone()),
                id: partition.name,
                start_bytes: start.unwrap_or(0),
                size_bytes: partition.size.unwrap_or(0),
                filesystem: partition.fstype,
                mount_points: partition
                    .mountpoints
                    .into_iter()
                    .flatten()
                    .flatten()
                    .collect(),
                protected,
            });
        }
        if !reasons.is_empty() {
            reasons.sort_unstable();
            reasons.dedup();
            inventory
                .warnings
                .push(format!("{}: {}", disk.id, reasons.join("; ")));
            disk.read_only = true;
        }
        inventory.disks.push(disk);
    }
    ordered(&mut inventory);
    Ok(inventory)
}

impl Device {
    fn is_in_use(&self) -> bool {
        self.mountpoints
            .iter()
            .flatten()
            .flatten()
            .any(|mount| !mount.is_empty())
    }
}

fn is_extended(partition_type: Option<&str>) -> bool {
    matches!(
        partition_type,
        Some("0x5" | "0x05" | "0xf" | "0x0f" | "0x85")
    )
}

fn protected_type(partition_type: Option<&str>, filesystem: Option<&str>) -> bool {
    matches!(
        filesystem,
        Some(
            "swap"
                | "crypto_LUKS"
                | "LVM2_member"
                | "linux_raid_member"
                | "BitLocker"
                | "zfs_member"
        )
    ) || partition_type.is_none_or(|value| {
        matches!(
            value.to_ascii_lowercase().as_str(),
            "c12a7328-f81f-11d2-ba4b-00a0c93ec93b" // EFI System
                | "21686148-6449-6e6f-744e-656564454649" // BIOS boot
                | "e3c9e316-0b5c-4db8-817d-f92df00215ae" // Microsoft reserved
                | "de94bba4-06d1-4d40-a16a-bfd50179d6ac" // Windows recovery
                | "ca7d7ccb-63ed-4c53-861c-1742536059cc" // Linux LUKS
                | "e6d6d379-f507-44c2-a23c-238f2a3df928" // Linux LVM
                | "a19d880f-05fc-4d3b-a006-743f0f84911e" // Linux RAID
                | "7c3457ef-0000-11aa-aa11-00306543ecac" // APFS container
                | "0x27" | "0x82" | "0x8e" | "0xef" | "0xfd"
        ) || is_extended(Some(value))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_four_k_layout_uses_512_byte_start_units() {
        let report = parse(include_bytes!("../../tests/fixtures/linux-lsblk.json")).unwrap();
        let disk = &report.disks[0];
        assert_eq!(report.disks.len(), 1);
        assert_eq!(disk.logical_sector_size, 4096);
        assert_eq!(disk.partitions[0].start_bytes, 1024 * 1024);
        assert!(disk.partitions[0].protected);
        assert!(!disk.partitions[1].protected);
        assert!(disk.partitions[2].protected);
        assert_eq!(disk.partitions[2].mount_points, vec!["/fixture"]);
    }

    #[test]
    fn a_zfs_pool_member_is_protected() {
        assert!(protected_type(
            Some("6a898cc3-1dd2-11b2-99a6-080020736631"),
            Some("zfs_member")
        ));
    }

    #[test]
    fn a_disk_held_by_lvm_says_why_planning_is_off() {
        let report = parse(
            br#"{"blockdevices":[{"name":"/dev/synth0","type":"disk","size":33554432,
                "log-sec":512,"children":[{"name":"/dev/mapper/synth","type":"lvm"}]}]}"#,
        )
        .unwrap();
        assert!(report.disks[0].read_only);
        assert!(report.warnings[0].contains("LVM"));
    }
}
