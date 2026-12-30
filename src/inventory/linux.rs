use super::{Disk, Inventory, Partition, PartitionTable, finalize_inventory};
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
            "NAME,TYPE,SIZE,START,LOG-SEC,MODEL,ROTA,TRAN,PTTYPE,PARTTYPE,PARTLABEL,FSTYPE,MOUNTPOINTS,RO",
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
    rota: Option<bool>,
    tran: Option<String>,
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
        let model = device
            .model
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned);
        let mut disk = Disk {
            device_token: None,
            id: device.name.clone(),
            name: model.clone().unwrap_or_else(|| device.name.clone()),
            model,
            // ROTA describes the block queue. Flash drives and virtual disks can
            // report the same value as SSDs, so do not claim a specific medium.
            media_type: device.rota.map(|rotating| {
                if rotating {
                    "Rotational"
                } else {
                    "Non-rotating"
                }
                .into()
            }),
            bus: device
                .tran
                .as_deref()
                .map(str::trim)
                .filter(|bus| !bus.is_empty())
                .map(|bus| {
                    if bus.eq_ignore_ascii_case("nvme") {
                        "NVMe".into()
                    } else {
                        bus.to_ascii_uppercase()
                    }
                }),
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
        let mut entries = device.children;
        while let Some(partition) = entries.pop() {
            if partition.kind != "part" {
                continue;
            }
            if is_extended(partition.parttype.as_deref()) {
                // The container can overlap its logical partitions. Keep the
                // data entries, but never infer gaps from this partial layout.
                disk.table = PartitionTable::Unknown;
                reasons.push("an extended MBR partition prevents determining free space");
                entries.extend(partition.children);
                continue;
            }
            // Linux reports START in 512-byte units even on a native 4K disk.
            let start = partition.start.and_then(|start| start.checked_mul(512));
            if start.is_none() || partition.size.unwrap_or(0) == 0 {
                reasons.push("one or more partition offsets or sizes are unavailable");
            }
            let reason = partition.protection_reason();
            disk.partitions.push(Partition {
                partition_token: None,
                write_blocked: false,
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
                    .filter(|point| !point.is_empty())
                    .collect(),
                protected: reason.is_some(),
                protection_reason: reason.map(str::to_owned),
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
    finalize_inventory(&mut inventory);
    Ok(inventory)
}

impl Device {
    fn protection_reason(&self) -> Option<&'static str> {
        if let Some(reason) = type_reason(self.parttype.as_deref(), self.fstype.as_deref()) {
            return Some(reason);
        }
        for mount in self.mountpoints.iter().flatten().flatten() {
            match mount.as_str() {
                "/" => return Some("Mounted as the running Linux system."),
                "/boot" | "/boot/efi" => return Some("Mounted for system startup."),
                _ => {}
            }
        }
        if self.children.iter().any(|child| child.kind == "crypt") {
            Some("In use by an encrypted volume.")
        } else if !self.children.is_empty() {
            Some("Another block device uses this partition.")
        } else if self.ro {
            Some("Linux reports this partition is read-only.")
        } else {
            None
        }
    }

    fn is_in_use(&self) -> bool {
        self.mountpoints
            .iter()
            .flatten()
            .flatten()
            .any(|mount| !mount.is_empty())
    }
}

fn is_extended(partition_type: Option<&str>) -> bool {
    partition_type.is_some_and(|kind| {
        ["0x5", "0x05", "0xf", "0x0f", "0x85"]
            .iter()
            .any(|value| kind.eq_ignore_ascii_case(value))
    })
}

fn type_reason(partition_type: Option<&str>, filesystem: Option<&str>) -> Option<&'static str> {
    let kind = partition_type.unwrap_or_default().to_ascii_lowercase();
    Some(match (kind.as_str(), filesystem) {
        ("ca7d7ccb-63ed-4c53-861c-1742536059cc", _) | (_, Some("crypto_LUKS")) => {
            "Encrypted Linux partition (LUKS)."
        }
        (_, Some("BitLocker")) => "BitLocker encryption is in use.",
        ("e6d6d379-f507-44c2-a23c-238f2a3df928" | "0x8e", _) | (_, Some("LVM2_member")) => {
            "Part of a Linux volume group (LVM)."
        }
        ("a19d880f-05fc-4d3b-a006-743f0f84911e" | "0xfd", _) | (_, Some("linux_raid_member")) => {
            "Part of a Linux RAID array."
        }
        ("0657fd6d-a4ab-43c4-84e5-0933c84b4f4f" | "0x82", _) | (_, Some("swap")) => {
            "Reserved for swap space."
        }
        (_, Some("zfs_member")) => "Part of a ZFS storage pool.",
        ("c12a7328-f81f-11d2-ba4b-00a0c93ec93b" | "0xef", _) => {
            "EFI system partition for computer startup."
        }
        ("21686148-6449-6e6f-744e-656564454649", _) => "Reserved for BIOS startup.",
        ("e3c9e316-0b5c-4db8-817d-f92df00215ae", _) => {
            "Windows reserves this partition for disk management."
        }
        ("de94bba4-06d1-4d40-a16a-bfd50179d6ac" | "0x27", _) => "Windows recovery partition.",
        ("7c3457ef-0000-11aa-aa11-00306543ecac", _) => "APFS container for macOS volumes.",
        ("", _) => "Partition type is unavailable.",
        _ => return None,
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
        assert_eq!(disk.model.as_deref(), Some("Synthetic disk"));
        assert!(disk.media_type.is_none() && disk.bus.is_none());
        assert_eq!(disk.logical_sector_size, 4096);
        assert_eq!(disk.partitions[0].start_bytes, 1024 * 1024);
        assert!(disk.partitions[0].protected);
        assert!(
            disk.partitions[0]
                .protection_reason
                .as_deref()
                .unwrap()
                .contains("EFI")
        );
        assert!(!disk.partitions[1].protected);
        assert!(disk.partitions[1].protection_reason.is_none());
        assert!(disk.partitions[2].protected);
        assert_eq!(disk.partitions[2].mount_points, vec!["/fixture"]);
        assert_eq!(
            disk.partitions[2].protection_reason.as_deref(),
            Some("Mounted at /fixture.")
        );
    }

    #[test]
    fn linux_reports_transport_and_rotation_without_guessing_an_ssd() {
        let report = parse(
            br#"{"blockdevices":[
            {"name":"/dev/test","type":"disk","size":33554432,"log-sec":512,
            "model":"  External  ","tran":"usb","rota":false,"children":[
                {"name":"/dev/test1","type":"part","start":2048,"size":1048576,
                 "parttype":"0x83","fstype":"crypto_LUKS"},
                {"name":"/dev/test2","type":"part","start":4096,"size":1048576,
                 "parttype":"0x83","mountpoints":["/"]}]},
            {"name":"/dev/test3","type":"disk","size":33554432,"log-sec":512,
            "tran":"nvme","rota":null}
        ]}"#,
        )
        .unwrap();
        let disk = &report.disks[0];
        assert_eq!(disk.model.as_deref(), Some("External"));
        assert_eq!(disk.bus.as_deref(), Some("USB"));
        assert_eq!(disk.media_type.as_deref(), Some("Non-rotating"));
        for (partition, keyword) in disk.partitions.iter().zip(["LUKS", "system"]) {
            assert!(partition.protected);
            assert!(
                partition
                    .protection_reason
                    .as_deref()
                    .unwrap()
                    .contains(keyword)
            );
        }
        assert_eq!(report.disks[1].bus.as_deref(), Some("NVMe"));
        assert!(report.disks[1].media_type.is_none());
    }

    #[test]
    fn linux_extended_mbr_retains_logical_partitions_without_inferring_free_space() {
        let report = parse(
            br#"{"blockdevices":[
            {"name":"/dev/test","type":"disk","size":33554432,"log-sec":512,
             "pttype":"dos","children":[
                {"name":"/dev/test1","type":"part","start":2048,"size":1048576,"parttype":"0x83"},
                {"name":"/dev/test2","type":"part","start":4096,"size":16777216,"parttype":"0x0F",
                 "children":[{"name":"/dev/test5","type":"part","start":6144,"size":1048576,
                              "parttype":"0x83","mountpoints":["/data"]}]},
                {"name":"/dev/test6","type":"part","start":10240,"size":1048576,
                 "parttype":"0x83","fstype":"crypto_LUKS"}
            ]}
        ]}"#,
        )
        .unwrap();
        let disk = &report.disks[0];
        assert!(disk.read_only);
        assert_eq!(disk.table, PartitionTable::Unknown);
        assert!(report.warnings[0].contains("extended MBR"));
        assert_eq!(disk.partitions.len(), 3);
        assert_eq!(disk.partitions[0].id, "/dev/test1");
        assert_eq!(disk.partitions[1].mount_points, ["/data"]);
        assert!(disk.partitions[1].protected && disk.partitions[2].protected);
        let plan = crate::Plan::new(disk.clone()).unwrap();
        assert!(plan.usable_extent().is_none());
        assert!(plan.free_extents().is_empty());
    }

    #[test]
    fn a_zfs_pool_member_is_protected() {
        assert!(
            type_reason(
                Some("6a898cc3-1dd2-11b2-99a6-080020736631"),
                Some("zfs_member")
            )
            .unwrap()
            .contains("ZFS")
        );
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
