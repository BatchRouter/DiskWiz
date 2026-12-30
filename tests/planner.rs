use diskwiz::{Disk, Extent, Operation, Partition, PartitionTable, Plan};
use serde_json::Value;

const MIB: u64 = 1024 * 1024;

fn create(start_bytes: u64, size_bytes: u64) -> Operation {
    Operation::Create {
        start_bytes,
        size_bytes,
        name: "Synthetic data".into(),
    }
}

#[test]
fn edits_update_free_extents_and_undo_restores_the_original() {
    let mut plan = Plan::new_image(32 * MIB).unwrap();
    let empty = plan.free_extents();
    assert_eq!(
        empty,
        [Extent {
            start_bytes: MIB,
            size_bytes: 31 * MIB - 33 * 512
        }]
    );
    plan.stage(create(MIB, 8 * MIB)).unwrap();
    plan.stage(create(13 * MIB, 8 * MIB)).unwrap();
    assert_eq!(
        plan.free_extents()[0],
        Extent {
            start_bytes: 9 * MIB,
            size_bytes: 4 * MIB
        }
    );

    let resize = |size_bytes| Operation::Resize {
        partition_id: "planned-1".into(),
        size_bytes,
    };
    assert!(plan.stage(resize(13 * MIB)).is_err());
    assert_eq!(plan.operations().len(), 2);
    assert_eq!(plan.disk().partitions[0].size_bytes, 8 * MIB);
    plan.stage(resize(12 * MIB)).unwrap();
    assert_eq!(plan.free_extents()[0].start_bytes, 21 * MIB);

    plan.stage(Operation::Delete {
        partition_id: "planned-2".into(),
    })
    .unwrap();
    assert_eq!(plan.disk().partitions.len(), 1);
    assert!(plan.undo());
    assert_eq!(plan.disk().partitions[1].id, "planned-2");
    assert!(plan.undo());
    assert!(plan.undo());
    assert!(plan.undo());
    assert!(!plan.undo());
    assert_eq!(plan.free_extents(), empty);
}

#[test]
fn invalid_offsets_reserved_ranges_and_overflows_are_rejected() {
    let mut plan = Plan::new_image(8 * MIB).unwrap();
    for operation in [
        create(512, MIB),
        create(MIB + 1, MIB),
        create(MIB, 0),
        create(MIB, 7 * MIB),
        create(u64::MAX - 511, 512),
        Operation::Create {
            start_bytes: MIB,
            size_bytes: MIB,
            name: "🧪".repeat(19),
        },
    ] {
        assert!(plan.stage(operation).is_err());
    }
    assert!(plan.disk().partitions.is_empty());
    assert!(plan.operations().is_empty());
}

#[test]
fn a_partition_before_the_first_mib_can_be_resized() {
    let mut disk = physical(PartitionTable::Mbr, false);
    disk.logical_sector_size = 512;
    disk.partitions[0].start_bytes = 63 * 512;
    let id = disk.partitions[0].id.clone();
    let size = disk.partitions[0].size_bytes;
    let mut plan = Plan::new(disk).unwrap();
    plan.stage(Operation::Resize {
        partition_id: id,
        size_bytes: size - 512,
    })
    .unwrap();
    assert!(plan.stage(create(63 * 512, 512)).is_err());
}

fn physical(table: PartitionTable, mounted: bool) -> Disk {
    Disk {
        id: "synthetic-disk".into(),
        name: "Synthetic disk".into(),
        model: None,
        media_type: None,
        bus: None,
        device_token: None,
        size_bytes: 64 * MIB,
        logical_sector_size: 4096,
        table,
        read_only: false,
        partitions: vec![Partition {
            id: "synthetic-partition".into(),
            partition_token: None,
            write_blocked: false,
            name: "Synthetic partition".into(),
            start_bytes: MIB,
            size_bytes: 8 * MIB,
            filesystem: Some("ext4".into()),
            mount_points: if mounted {
                vec!["/fixture".into()]
            } else {
                Vec::new()
            },
            protected: false,
            protection_reason: None,
        }],
    }
}

#[test]
fn protected_deletion_is_explicit_reversible_and_only_for_protected_physical_partitions() {
    let partition_id = "synthetic-partition".to_owned();
    let reviewed = Operation::DeleteProtected {
        partition_id: partition_id.clone(),
    };
    for (protected, mounted) in [(true, false), (false, true), (true, true)] {
        let mut disk = physical(PartitionTable::Gpt, mounted);
        disk.partitions[0].protected = protected;
        let mut plan = Plan::new(disk.clone()).unwrap();
        assert!(
            plan.stage(Operation::Delete {
                partition_id: partition_id.clone()
            })
            .is_err()
        );
        assert!(
            plan.stage(Operation::Resize {
                partition_id: partition_id.clone(),
                size_bytes: MIB
            })
            .is_err()
        );
        plan.stage(reviewed.clone()).unwrap();
        assert!(plan.disk().partitions.is_empty());
        assert!(plan.stage(reviewed.clone()).is_err());
        let json: Value = serde_json::from_str(&plan.export_json().unwrap()).unwrap();
        assert_eq!(json["operations"][0]["kind"], "delete_protected");
        assert!(plan.undo());
        assert_eq!(plan.disk(), &disk);
        assert!(plan.redo());
        assert!(plan.disk().partitions.is_empty());
        assert_eq!(plan.original(), &disk);
    }

    let mut busy = physical(PartitionTable::Gpt, true);
    busy.partitions[0].write_blocked = true;
    busy.partitions[0].protected = true;
    let mut active_system = Plan::new(busy.clone()).unwrap();
    assert!(active_system.stage(reviewed.clone()).is_err());
    assert_eq!(active_system.disk(), &busy);
    let mut unprotected = Plan::new(physical(PartitionTable::Mbr, false)).unwrap();
    assert!(unprotected.stage(reviewed).is_err());
    let mut image = Plan::new_image(8 * MIB).unwrap();
    image.stage(create(MIB, MIB)).unwrap();
    assert!(
        image
            .stage(Operation::DeleteProtected {
                partition_id: "planned-1".into()
            })
            .is_err()
    );
}

#[test]
fn protected_usb_boot_partition_before_one_mib_preserves_the_exact_free_tail() {
    let mut disk = physical(PartitionTable::Mbr, true);
    disk.size_bytes = 60 * 1024 * MIB;
    disk.bus = Some("USB".into());
    disk.logical_sector_size = 512;
    let part = &mut disk.partitions[0];
    part.filesystem = Some("FAT32".into());
    part.start_bytes = 16_384;
    part.size_bytes = 42_975_232;
    part.protected = true;
    part.protection_reason = Some("Marked for BIOS startup.".into());
    let id = part.id.clone();
    let mut plan = Plan::new(disk).unwrap();
    for edit in [
        Operation::Delete {
            partition_id: id.clone(),
        },
        Operation::Resize {
            partition_id: id,
            size_bytes: 64 * MIB,
        },
        create(MIB, MIB),
    ] {
        assert!(plan.stage(edit).is_err());
        assert_eq!(plan.original(), plan.disk());
        assert!(plan.operations().is_empty());
    }
    assert_eq!(
        plan.free_extents(),
        [Extent {
            start_bytes: 42_991_616,
            size_bytes: 64_381_517_824,
        }]
    );
}

#[test]
fn protects_mounted_and_reserved_partitions_and_rejects_unknown_geometry() {
    let delete = Operation::Delete {
        partition_id: "synthetic-partition".into(),
    };
    let mut plan = Plan::new(physical(PartitionTable::Gpt, true)).unwrap();
    assert!(plan.stage(delete.clone()).is_err());
    let mut disk = physical(PartitionTable::Gpt, false);
    disk.partitions[0].protected = true;
    let mut plan = Plan::new(disk).unwrap();
    assert!(plan.stage(delete).is_err());
    assert!(plan.stage(create(9 * MIB, 512)).is_err());
    assert!(plan.stage(create(9 * MIB, 4096)).is_ok());

    let mut plan = Plan::new(physical(PartitionTable::Unknown, false)).unwrap();
    assert!(plan.free_extents().is_empty());
    assert!(plan.stage(create(9 * MIB, MIB)).is_err());

    let mut disk = physical(PartitionTable::Mbr, false);
    disk.partitions[0].start_bytes = 0;
    assert!(Plan::new(disk).is_err());
}

#[test]
fn physical_gpt_partitions_must_leave_room_for_both_header_and_table_copies() {
    for (sector, table_sectors) in [(512_u64, 32), (4096, 4)] {
        let mut disk = physical(PartitionTable::Gpt, false);
        disk.logical_sector_size = sector as u32;
        let first = (2 + table_sectors) * sector;
        let end = disk.size_bytes - (1 + table_sectors) * sector;
        disk.partitions[0].start_bytes = first;
        disk.partitions[0].size_bytes = end - first;
        let mut plan = Plan::new(disk.clone()).unwrap();
        assert!(plan.free_extents().is_empty());
        assert!(
            plan.stage(Operation::Resize {
                partition_id: "synthetic-partition".into(),
                size_bytes: end - first + sector,
            })
            .is_err()
        );
        assert!(plan.operations().is_empty());

        disk.partitions[0].start_bytes -= sector;
        assert!(Plan::new(disk.clone()).is_err());
        disk.partitions[0].start_bytes = first;
        disk.partitions[0].size_bytes += sector;
        assert!(Plan::new(disk.clone()).is_err());

        disk.partitions.clear();
        disk.size_bytes = (3 + 2 * table_sectors) * sector;
        assert!(Plan::new(disk).is_err());
    }
}

#[test]
fn read_only_disks_refuse_every_operation_without_changing_the_export() {
    let mut disk = physical(PartitionTable::Gpt, false);
    disk.read_only = true;
    let mut plan = Plan::new(disk).unwrap();
    let original = plan.export_json().unwrap();
    for operation in [
        create(10 * MIB, MIB),
        Operation::Resize {
            partition_id: "synthetic-partition".into(),
            size_bytes: MIB,
        },
        Operation::Delete {
            partition_id: "synthetic-partition".into(),
        },
        Operation::DeleteProtected {
            partition_id: "synthetic-partition".into(),
        },
    ] {
        assert!(plan.stage(operation).is_err());
        assert_eq!(plan.export_json().unwrap(), original);
    }
}

#[test]
fn exported_plan_contains_both_original_and_projected_geometry() {
    let mut plan = Plan::new(physical(PartitionTable::Gpt, false)).unwrap();
    plan.stage(Operation::Resize {
        partition_id: "synthetic-partition".into(),
        size_bytes: 4 * MIB,
    })
    .unwrap();
    let json: Value = serde_json::from_str(&plan.export_json().unwrap()).unwrap();
    assert_eq!(json["target"], "physical");
    assert_eq!(json["schema_version"], 1);
    assert_eq!(json["original"]["partitions"][0]["size_bytes"], 8 * MIB);
    assert_eq!(json["projected"]["partitions"][0]["size_bytes"], 4 * MIB);
    assert_eq!(json["operations"][0]["kind"], "resize");
}
