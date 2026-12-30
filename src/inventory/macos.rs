use super::{Disk, Inventory, Partition, PartitionTable, finalize_inventory};
use crate::DiskWizError;
use serde::Deserialize;

#[cfg(target_os = "macos")]
pub(super) fn read() -> Result<Inventory, DiskWizError> {
    use std::process::Command;

    let output = super::run(
        Command::new("/usr/sbin/diskutil").args(["list", "-plist", "physical"]),
        "diskutil list",
    )?;
    parse(&output, |id| {
        super::run(
            Command::new("/usr/sbin/diskutil").args(["info", "-plist", id]),
            "diskutil info",
        )
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Listing {
    all_disks_and_partitions: Vec<ListedDisk>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ListedDisk {
    device_identifier: String,
    content: Option<String>,
    size: Option<u64>,
    #[serde(default)]
    partitions: Vec<ListedPartition>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ListedPartition {
    device_identifier: String,
    content: Option<String>,
    volume_name: Option<String>,
    size: Option<u64>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Info {
    device_identifier: Option<String>,
    parent_whole_disk: Option<String>,
    media_name: Option<String>,
    bus_protocol: Option<String>,
    solid_state: Option<bool>,
    device_block_size: Option<u32>,
    total_size: Option<u64>,
    partition_map_partition_offset: Option<u64>,
    writable_media: Option<bool>,
    writable: Option<bool>,
    content: Option<String>,
    filesystem_type: Option<String>,
    mount_point: Option<String>,
    bootable: Option<bool>,
    encrypted: Option<bool>,
    #[serde(rename = "APFSEncrypted")]
    apfs_encrypted: Option<bool>,
    #[serde(rename = "RAIDMaster")]
    raid_master: Option<bool>,
    #[serde(rename = "RAIDSlice")]
    raid_slice: Option<bool>,
}

pub(super) fn parse(
    bytes: &[u8],
    lookup: impl Fn(&str) -> Result<Vec<u8>, DiskWizError>,
) -> Result<Inventory, DiskWizError> {
    let list: Listing = plist::from_bytes(bytes)
        .map_err(|error| DiskWizError::new(format!("Couldn't decode diskutil list: {error}")))?;
    let mut inventory = Inventory::default();
    for device in list.all_disks_and_partitions {
        let disk_id = device.device_identifier;
        if !valid_identifier(&disk_id) {
            inventory
                .warnings
                .push("diskutil returned an unsupported device identifier".into());
            continue;
        }

        let info = read_info(&lookup, &disk_id, &mut inventory.warnings);
        let mut disk = Disk {
            device_token: None,
            name: info
                .media_name
                .as_deref()
                .filter(|name| !name.is_empty())
                .unwrap_or(&disk_id)
                .to_owned(),
            id: disk_id,
            model: info.media_name.filter(|name| !name.trim().is_empty()),
            media_type: info
                .solid_state
                .map(|solid| if solid { "SSD" } else { "HDD" }.into()),
            bus: info.bus_protocol.filter(|bus| !bus.trim().is_empty()),
            size_bytes: info.total_size.or(device.size).unwrap_or(0),
            logical_sector_size: info.device_block_size.unwrap_or(0),
            table: match device.content.as_deref() {
                Some("GUID_partition_scheme") => PartitionTable::Gpt,
                Some("FDisk_partition_scheme") => PartitionTable::Mbr,
                _ => PartitionTable::Unknown,
            },
            read_only: !info.writable_media.or(info.writable).unwrap_or(false)
                || info.raid_master.unwrap_or(false)
                || info.raid_slice.unwrap_or(false)
                || info.mount_point.is_some_and(|point| !point.is_empty()),
            partitions: Vec::new(),
        };

        for partition in device.partitions {
            let id = partition.device_identifier;
            if !valid_identifier(&id) {
                disk.read_only = true;
                disk.table = PartitionTable::Unknown;
                inventory.warnings.push(format!(
                    "{} contains an unsupported device identifier",
                    disk.id
                ));
                continue;
            }
            let details = read_info(&lookup, &id, &mut inventory.warnings);
            let start = details
                .partition_map_partition_offset
                .filter(|_| details.parent_whole_disk.as_deref() == Some(disk.id.as_str()));
            if start.is_none() {
                disk.read_only = true;
                inventory
                    .warnings
                    .push(format!("Partition offset is unavailable for {id}"));
            }
            let kind = details.content.as_deref().or(partition.content.as_deref());
            let reason = details.protection_reason(kind);
            let mount_points: Vec<_> = details
                .mount_point
                .into_iter()
                .filter(|point| !point.is_empty())
                .collect();
            disk.partitions.push(Partition {
                partition_token: None,
                write_blocked: false,
                name: partition
                    .volume_name
                    .or_else(|| kind.map(str::to_owned))
                    .unwrap_or_else(|| id.clone()),
                id,
                start_bytes: start.unwrap_or(0),
                size_bytes: details.total_size.or(partition.size).unwrap_or(0),
                filesystem: details.filesystem_type,
                mount_points,
                protected: reason.is_some(),
                protection_reason: reason.map(str::to_owned),
            });
        }
        inventory.disks.push(disk);
    }
    finalize_inventory(&mut inventory);
    Ok(inventory)
}

impl Info {
    fn protection_reason(&self, kind: Option<&str>) -> Option<&'static str> {
        if self.encrypted == Some(true) || self.apfs_encrypted == Some(true) {
            return Some("This volume is encrypted.");
        }
        if self.raid_master == Some(true) || self.raid_slice == Some(true) {
            return Some("Part of a RAID array.");
        }
        match kind {
            Some("EFI") => return Some("EFI system partition for computer startup."),
            Some("Apple_APFS_Recovery" | "Apple_Recovery") => {
                return Some("macOS recovery partition.");
            }
            Some("Apple_APFS_ISC") => return Some("Reserved for Mac startup and security."),
            Some("Apple_APFS") => return Some("APFS container for macOS volumes."),
            Some("Apple_Boot") => return Some("Reserved for Mac startup or recovery."),
            _ => {}
        }
        if self.bootable == Some(true) {
            return Some("macOS marks this partition as bootable.");
        }
        match self.writable_media.or(self.writable) {
            None => Some("macOS could not confirm write access."),
            Some(false) => Some("macOS reports this partition is read-only."),
            Some(true) => match kind {
                Some("Apple_HFS" | "Microsoft Basic Data" | "DOS_FAT_32" | "Linux Filesystem") => {
                    None
                }
                _ => Some("DiskWiz cannot edit this partition type."),
            },
        }
    }
}

fn valid_identifier(id: &str) -> bool {
    id.strip_prefix("disk").is_some_and(|tail| {
        tail.split('s')
            .all(|segment| !segment.is_empty() && segment.bytes().all(|byte| byte.is_ascii_digit()))
    })
}

fn read_info(
    lookup: &impl Fn(&str) -> Result<Vec<u8>, DiskWizError>,
    id: &str,
    warnings: &mut Vec<String>,
) -> Info {
    if let Ok(bytes) = lookup(id)
        && let Ok(info) = plist::from_bytes::<Info>(&bytes)
        && info.device_identifier.as_deref() == Some(id)
    {
        return info;
    }
    warnings.push(format!("Disk metadata is unavailable for {id}"));
    Info::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_uses_reported_byte_offsets_and_protects_apfs() {
        let listing = include_bytes!("../../tests/fixtures/macos-list.plist");
        let report = parse(listing, |id| {
            let bytes: &[u8] = match id {
                "disk3" => include_bytes!("../../tests/fixtures/macos-disk.plist"),
                "disk3s1" => include_bytes!("../../tests/fixtures/macos-partition.plist"),
                _ => panic!("unexpected identifier"),
            };
            Ok(bytes.to_vec())
        })
        .unwrap();
        assert!(report.warnings.is_empty());
        assert_eq!(report.disks[0].logical_sector_size, 4096);
        assert_eq!(report.disks[0].table, PartitionTable::Gpt);
        assert_eq!(report.disks[0].model.as_deref(), Some("Synthetic disk"));
        assert!(report.disks[0].media_type.is_none());
        let partition = &report.disks[0].partitions[0];
        assert_eq!(partition.start_bytes, 524_312_576);
        assert!(partition.protected);
        assert!(
            partition
                .protection_reason
                .as_deref()
                .unwrap()
                .contains("APFS")
        );
    }

    #[test]
    fn diskutil_reports_the_bus_medium_and_encrypted_volume() {
        let listing = include_bytes!("../../tests/fixtures/macos-list.plist");
        let report = parse(listing, |id| {
            let bytes = match id {
                "disk3" => include_str!("../../tests/fixtures/macos-disk.plist").replace(
                    "</dict>",
                    "<key>SolidState</key><true/><key>BusProtocol</key><string>USB</string></dict>",
                ),
                "disk3s1" => include_str!("../../tests/fixtures/macos-partition.plist")
                    .replace("</dict>", "<key>APFSEncrypted</key><true/></dict>"),
                _ => panic!("unexpected identifier"),
            };
            Ok(bytes.into_bytes())
        })
        .unwrap();
        let disk = &report.disks[0];
        assert_eq!(disk.bus.as_deref(), Some("USB"));
        assert_eq!(disk.media_type.as_deref(), Some("SSD"));
        assert!(disk.partitions[0].protected);
        assert!(
            disk.partitions[0]
                .protection_reason
                .as_deref()
                .unwrap()
                .contains("encrypted")
        );
    }

    #[test]
    fn missing_macos_details_disable_planning_instead_of_guessing() {
        let listing = include_bytes!("../../tests/fixtures/macos-list.plist");
        let report = parse(listing, |_| Err(DiskWizError::new("disk disappeared"))).unwrap();
        assert!(report.disks[0].read_only);
        assert!(!report.warnings.is_empty());
        assert!(crate::Plan::new(report.disks[0].clone()).is_err());
    }
}
