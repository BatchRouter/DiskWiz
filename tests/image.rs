use diskwiz::{Disk, Operation, PartitionTable, Plan, create_image, write_plan};
use std::fs;
use std::io::{Read, Seek, SeekFrom};

const MIB: u64 = 1024 * 1024;

fn read_at(file: &mut fs::File, lba: u64, length: usize) -> Vec<u8> {
    let mut bytes = vec![0; length];
    file.seek(SeekFrom::Start(lba * 512)).unwrap();
    file.read_exact(&mut bytes).unwrap();
    bytes
}

fn le_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn le_u64(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

#[test]
fn new_image_has_matching_primary_and_backup_gpt_with_valid_checksums() {
    let fixture = tempfile::tempdir().unwrap();
    let image = fixture.path().join("fresh.img");
    let mut plan = Plan::new_image(32 * MIB).unwrap();
    plan.stage(Operation::Create {
        start_bytes: MIB,
        size_bytes: 8 * MIB,
        name: "Synthetic Ω".into(),
    })
    .unwrap();
    create_image(&image, &plan).unwrap();
    let mut file = fs::File::open(image).unwrap();
    assert_eq!(file.metadata().unwrap().len(), 32 * MIB);
    let last = 32 * MIB / 512 - 1;
    let mbr = read_at(&mut file, 0, 512);
    assert_eq!(mbr[450], 0xee);
    assert_eq!(&mbr[510..], &[0x55, 0xaa]);
    let primary = read_at(&mut file, 1, 512);
    let backup = read_at(&mut file, last, 512);
    let mut table = Vec::new();
    for (header, current, other) in [(primary, 1, last), (backup, last, 1)] {
        assert_eq!(&header[..8], b"EFI PART");
        assert_eq!(le_u64(&header, 24), current);
        assert_eq!(le_u64(&header, 32), other);
        assert_eq!(le_u64(&header, 40), 2048);
        assert_eq!(le_u64(&header, 48), last - 33);
        assert_eq!(
            le_u64(&header, 72),
            if current == 1 { 2 } else { last - 32 }
        );
        let mut bytes = header[..92].to_vec();
        let checksum = le_u32(&bytes, 16);
        bytes[16..20].fill(0);
        assert_eq!(crc32fast::hash(&bytes), checksum);
        let entries = read_at(&mut file, le_u64(&header, 72), 128 * 128);
        assert_eq!(crc32fast::hash(&entries), le_u32(&header, 88));
        if table.is_empty() {
            table = entries;
        } else {
            assert_eq!(table, entries);
        }
    }
    assert_eq!(le_u64(&table, 32), 2048);
    assert_eq!(le_u64(&table, 40), 18431);
    assert_eq!(read_at(&mut file, 2048, 512), vec![0; 512]);
    let name: Vec<_> = table[56..128]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| u16::from_le_bytes(pair))
        .take_while(|&unit| unit != 0)
        .collect();
    assert_eq!(String::from_utf16(&name).unwrap(), "Synthetic Ω");
}

#[test]
fn insufficient_space_blocks_image_creation_without_leaving_a_draft() {
    let fixture = tempfile::tempdir().unwrap();
    let image = fixture.path().join("too-large.img");
    let size = i64::MAX as u64 - 511;
    let plan = Plan::new_image(size).unwrap();
    let error = create_image(&image, &plan).unwrap_err().to_string();
    assert!(error.contains("Not enough space"), "{error}");
    assert!(error.contains(&size.to_string()) && error.contains("available"));
    assert_eq!(fs::read_dir(fixture.path()).unwrap().count(), 0);
}

#[test]
fn ambiguous_paths_are_rejected_without_creating_a_file_or_draft() {
    let fixture = tempfile::tempdir().unwrap();
    let plan = Plan::new_image(2 * MIB).unwrap();
    for path in [
        "disk.img/",
        "disk.img/.",
        "disk.img\n.img",
        "other.json",
        "bad\0.img",
    ] {
        assert!(
            create_image(&fixture.path().join(path), &plan).is_err(),
            "{path:?}"
        );
    }
    for path in ["data.json/", "data.json/.", "other.img", "bad\0.json"] {
        assert!(
            write_plan(&fixture.path().join(path), &plan).is_err(),
            "{path:?}"
        );
    }
    let missing = fixture.path().join("missing/plan.json");
    let error = write_plan(&missing, &plan).unwrap_err();
    assert!(error.to_string().contains("missing"));
    assert_eq!(fs::read_dir(fixture.path()).unwrap().count(), 0);
}

#[test]
fn successful_exports_leave_only_the_requested_files() {
    let fixture = tempfile::tempdir().unwrap();
    let plan = Plan::new_image(2 * MIB).unwrap();
    let image = fixture.path().join("disk.IMG");
    let json = fixture.path().join("plan.JSON");
    create_image(&image, &plan).unwrap();
    write_plan(&json, &plan).unwrap();
    assert_eq!(
        fs::read_to_string(&json).unwrap().trim_end(),
        plan.export_json().unwrap()
    );
    assert_eq!(fs::read_dir(fixture.path()).unwrap().count(), 2);
    for path in [image, json] {
        let meta = fs::symlink_metadata(&path).unwrap();
        assert!(meta.is_file());
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            const FILE_ATTRIBUTE_TEMPORARY: u32 = 0x100;
            assert_eq!(meta.file_attributes() & FILE_ATTRIBUTE_TEMPORARY, 0);
            assert!(!meta.permissions().readonly());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(meta.permissions().mode() & 0o077, 0);
        }
    }
}

#[test]
fn existing_files_are_never_overwritten_and_physical_plans_cannot_write_images() {
    let fixture = tempfile::tempdir().unwrap();
    let image = fixture.path().join("exists.img");
    let report = fixture.path().join("exists.json");
    fs::write(&image, "sentinel").unwrap();
    fs::write(&report, "sentinel").unwrap();
    let plan = Plan::new_image(2 * MIB).unwrap();
    assert!(create_image(&image, &plan).is_err());
    assert!(write_plan(&report, &plan).is_err());
    assert_eq!(fs::read(&image).unwrap(), b"sentinel");
    assert_eq!(fs::read(&report).unwrap(), b"sentinel");

    let physical = Plan::new(Disk {
        device_token: None,
        id: "synthetic".into(),
        name: "Synthetic".into(),
        model: None,
        media_type: None,
        bus: None,
        size_bytes: 2 * MIB,
        logical_sector_size: 512,
        table: PartitionTable::Gpt,
        read_only: false,
        partitions: Vec::new(),
    })
    .unwrap();
    let output = fixture.path().join("uncreated.img");
    assert!(create_image(&output, &physical).is_err());
    assert!(!output.exists());
}

#[cfg(unix)]
#[test]
fn image_creation_does_not_follow_an_existing_output_symlink() {
    let fixture = tempfile::tempdir().unwrap();
    let target = fixture.path().join("absent.img");
    let link = fixture.path().join("link.img");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let plan = Plan::new_image(2 * MIB).unwrap();
    assert!(create_image(&link, &plan).is_err());
    assert!(!target.exists());
    assert!(fs::symlink_metadata(link).unwrap().is_symlink());
}

#[cfg(windows)]
#[test]
fn image_creation_rejects_device_names_and_alternate_data_streams() {
    let fixture = tempfile::tempdir().unwrap();
    let plan = Plan::new_image(2 * MIB).unwrap();
    for name in ["NUL.img", "COM¹.img", "normal.img:stream.img"] {
        let path = fixture.path().join(name);
        let error = create_image(&path, &plan).unwrap_err();
        assert!(error.to_string().contains("normal file"));
    }
}
