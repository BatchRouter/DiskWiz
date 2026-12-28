use diskwiz::{Operation, PartitionTable, Plan, create_image, inspect_image};
use std::fs;
use std::path::Path;
use uuid::Uuid;

const MIB: usize = 1 << 20;
const K64: usize = 65536;

fn gpt(path: &Path) -> Vec<u8> {
    let mut plan = Plan::new_image(4 * MIB as u64).unwrap();
    plan.stage(Operation::Create {
        start_bytes: MIB as u64,
        size_bytes: MIB as u64,
        name: "Résumé Ω".into(),
    })
    .unwrap();
    create_image(path, &plan).unwrap();
    fs::read(path).unwrap()
}

fn mbr() -> Vec<u8> {
    let mut b = vec![0; 4 * MIB];
    b[446] = 0x80;
    b[450] = 0x83;
    b[454..458].copy_from_slice(&256_u32.to_le_bytes());
    b[458..462].copy_from_slice(&512_u32.to_le_bytes());
    b[510..512].copy_from_slice(&[0x55, 0xaa]);
    b
}

fn assert_protected(path: &Path, expected: &[u8], table: PartitionTable, sector: u32) {
    let disk = inspect_image(path).unwrap();
    assert!(disk.read_only);
    assert_eq!(disk.size_bytes, 4 * MIB as u64);
    assert_eq!(disk.logical_sector_size, sector);
    assert_eq!(disk.table, table);
    assert_eq!(disk.partitions.len(), 1);
    let p = &disk.partitions[0];
    assert!(p.protected && p.protection_reason.is_some());
    assert!(p.mount_points.is_empty() && p.filesystem.is_none());
    if table == PartitionTable::Gpt {
        assert_eq!(p.name, "Résumé Ω");
        assert_eq!((p.start_bytes, p.size_bytes), (MIB as u64, MIB as u64));
    } else {
        assert_eq!(
            (p.start_bytes, p.size_bytes),
            (256 * u64::from(sector), 512 * u64::from(sector))
        );
    }
    assert_eq!(fs::read(path).unwrap(), expected);
}

#[test]
fn raw_gpt_and_mbr_inspection_preserves_input() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data.IMG");
    let raw = gpt(&path);
    assert_protected(&path, &raw, PartitionTable::Gpt, 512);
    let raw = mbr();
    fs::write(&path, &raw).unwrap();
    assert_protected(&path, &raw, PartitionTable::Mbr, 512);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn gpt_cannot_fall_back_to_mbr_or_accept_a_damaged_copy() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data.img");
    let mut raw = gpt(&path);
    for offset in [450, 510, 512, 528, 1024, raw.len() - 1024, raw.len() - 512] {
        raw[offset] ^= 1;
        fs::write(&path, &raw).unwrap();
        assert!(inspect_image(&path).is_err(), "corruption at {offset}");
        raw[offset] ^= 1;
    }
    // Even matching primary/backup headers with valid CRCs cannot request
    // an unbounded allocation or seek outside the image.
    for offset in [512, raw.len() - 512] {
        let h = &mut raw[offset..offset + 92];
        h[80..84].fill(0xff);
        h[16..20].fill(0);
        let crc = crc32fast::hash(h);
        h[16..20].copy_from_slice(&crc.to_le_bytes());
    }
    fs::write(&path, raw).unwrap();
    assert!(
        inspect_image(&path)
            .unwrap_err()
            .to_string()
            .contains("oversized")
    );
}

#[test]
fn invalid_mbr_entries_and_unrecognized_boot_sectors_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data.img");
    let mut raw = mbr();
    for (offset, value) in [(446, 1), (450, 0), (450, 5), (450, 0xee), (461, 0xff)] {
        let old = raw[offset];
        raw[offset] = value;
        fs::write(&path, &raw).unwrap();
        assert!(inspect_image(&path).is_err());
        raw[offset] = old;
    }
    raw.copy_within(446..462, 462);
    raw[462] = 0;
    fs::write(&path, &raw).unwrap();
    assert!(
        inspect_image(&path)
            .unwrap_err()
            .to_string()
            .contains("Overlapping")
    );
    raw[446..510].fill(0);
    for len in [0, 511, 512, 1024, raw.len() - 1] {
        fs::write(&path, &raw[..len]).unwrap();
        assert!(inspect_image(&path).is_err());
    }
}

fn seal(record: &mut [u8]) {
    record[4..8].fill(0);
    let crc = crc32c::crc32c(record);
    record[4..8].copy_from_slice(&crc.to_le_bytes());
}

// Small standalone MS-VHDX v1 container. The dynamic variant has two
// unallocated middle blocks and stores the last payload before the first.
fn vhdx(raw: &[u8], fixed: bool, sector: u32) -> Vec<u8> {
    let mut b = vec![0; if fixed { 8 * MIB } else { 6 * MIB }];
    b[..8].copy_from_slice(b"vhdxfile");
    for i in [1, 2] {
        let h = &mut b[i * K64..i * K64 + 4096];
        h[..4].copy_from_slice(b"head");
        h[8] = i as u8;
        h[66] = 1;
        h[68..72].copy_from_slice(&(MIB as u32).to_le_bytes());
        h[72..80].copy_from_slice(&(MIB as u64).to_le_bytes());
        seal(h);
    }
    let table = &mut b[3 * K64..4 * K64];
    table[..4].copy_from_slice(b"regi");
    table[8] = 2;
    for (offset, id, index) in [
        (16, "2DC27766-F623-4200-9D64-115E9BFD4A08", 2),
        (48, "8B7CA206-4790-4B9A-B8FE-575F050F886E", 3),
    ] {
        table[offset..offset + 16].copy_from_slice(&Uuid::parse_str(id).unwrap().to_bytes_le());
        table[offset + 18] = index * 16;
        table[offset + 26] = 16;
        table[offset + 28] = 1;
    }
    seal(table);
    b.copy_within(3 * K64..4 * K64, 4 * K64);

    let meta = &mut b[3 * MIB..4 * MIB];
    meta[..8].copy_from_slice(b"metadata");
    meta[10] = 5;
    for (i, (id, len)) in [
        ("CAA16737-FA36-4D43-B3B6-33F0AA44E76B", 8),
        ("2FA54224-CD1B-4876-B211-5DBED83BF4B8", 8),
        ("BECA12AB-B2E6-4523-93EF-C309E000C746", 16),
        ("8141BF1D-A96F-4709-BA47-F233A8FAAB5F", 4),
        ("CDA348C7-445D-4471-9CC9-E9885251C556", 4),
    ]
    .into_iter()
    .enumerate()
    {
        let start = 32 + 32 * i;
        meta[start..start + 16].copy_from_slice(&Uuid::parse_str(id).unwrap().to_bytes_le());
        meta[start + 16..start + 20].copy_from_slice(&((K64 + 16 * i) as u32).to_le_bytes());
        meta[start + 20] = len;
        meta[start + 24] = if i == 0 { 4 } else { 6 };
    }
    meta[K64..K64 + 4].copy_from_slice(&(MIB as u32).to_le_bytes());
    meta[K64 + 4] = u8::from(fixed);
    meta[K64 + 16..K64 + 24].copy_from_slice(&(raw.len() as u64).to_le_bytes());
    meta[K64 + 32..K64 + 48].copy_from_slice(&Uuid::new_v4().to_bytes_le());
    for start in [K64 + 48, K64 + 64] {
        meta[start..start + 4].copy_from_slice(&sector.to_le_bytes());
    }
    for i in 0..4 {
        if !fixed && (1..=2).contains(&i) {
            continue;
        }
        let start = (if fixed {
            i + 4
        } else if i == 0 {
            5
        } else {
            4
        }) * MIB;
        let bat = 2 * MIB + 8 * i;
        b[bat..bat + 8].copy_from_slice(&(start as u64 | 6).to_le_bytes());
        b[start..start + MIB].copy_from_slice(&raw[i * MIB..(i + 1) * MIB]);
    }
    b
}
#[test]
fn fixed_and_dynamic_vhdx_use_virtual_offsets_and_sector_sizes() {
    let dir = tempfile::tempdir().unwrap();
    let raw = gpt(&dir.path().join("source.img"));
    let path = dir.path().join("disk.VHDX");
    for fixed in [false, true] {
        let image = vhdx(&raw, fixed, 512);
        fs::write(&path, &image).unwrap();
        assert_protected(&path, &image, PartitionTable::Gpt, 512);
        let image = vhdx(&mbr(), fixed, 4096);
        fs::write(&path, &image).unwrap();
        assert_protected(&path, &image, PartitionTable::Mbr, 4096);
    }
}

#[test]
fn rejects_parent_disks_and_a_dirty_active_header_even_with_a_clean_older_header() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("disk.vhdx");
    let mut image = vhdx(&mbr(), false, 512);
    image[3 * MIB + K64 + 4] = 2;
    fs::write(&path, &image).unwrap();
    assert!(
        inspect_image(&path)
            .unwrap_err()
            .to_string()
            .contains("Differencing")
    );
    image[3 * MIB + K64 + 4] = 0;
    image[2 * K64 + 48] = 1;
    seal(&mut image[2 * K64..2 * K64 + 4096]);
    fs::write(&path, &image).unwrap();
    assert!(
        inspect_image(&path)
            .unwrap_err()
            .to_string()
            .contains("pending log")
    );
    assert_eq!(fs::read(&path).unwrap(), image);
}

#[test]
fn vhdx_checks_redundant_records_metadata_ranges_and_payload_mappings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("disk.vhdx");
    let mut image = vhdx(&mbr(), false, 512);
    image[K64 + 4] ^= 1;
    image[3 * K64 + 4] ^= 1;
    fs::write(&path, &image).unwrap();
    assert_protected(&path, &image, PartitionTable::Mbr, 512);
    for (offset, value) in [
        (0, 0),
        (2 * K64 + 4, image[2 * K64 + 4] ^ 1),
        (4 * K64 + 4, image[4 * K64 + 4] ^ 1),
        (3 * MIB + 32 + 19, 0xff),
        (3 * MIB + K64 + 23, 0xff),
        (3 * MIB + K64 + 49, 0),
        (2 * MIB, 7),
        (2 * MIB + 2, 32),
        (2 * MIB + 7, 0xff),
    ] {
        let old = image[offset];
        image[offset] = value;
        fs::write(&path, &image).unwrap();
        assert!(inspect_image(&path).is_err(), "corruption at {offset}");
        image[offset] = old;
    }
}

#[test]
fn input_must_be_a_regular_image_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("disk.img");
    fs::create_dir(&path).unwrap();
    assert!(inspect_image(&path).is_err());
    let other = dir.path().join("disk.bin");
    fs::write(&other, mbr()).unwrap();
    assert!(inspect_image(&other).is_err());
    #[cfg(unix)]
    {
        let link = dir.path().join("link.img");
        std::os::unix::fs::symlink(&other, &link).unwrap();
        assert!(inspect_image(&link).is_err());
    }
    #[cfg(windows)]
    for name in ["NUL.img", "COM¹.img", "disk.bin:stream.img"] {
        assert!(
            inspect_image(&dir.path().join(name))
                .unwrap_err()
                .to_string()
                .contains("normal file")
        );
    }
}
// Repack both GPT copies for larger logical sectors or a larger virtual
// address space. The latter is represented by its first and last MiB only.
fn repack_gpt(raw: &[u8], sector: usize, size: u64) -> Vec<u8> {
    let mut disk = vec![0; raw.len()];
    let last = size / (sector as u64) - 1;
    let backup = last - (16384 / sector) as u64;
    disk[..512].copy_from_slice(&raw[..512]);
    disk[458..462].copy_from_slice(&(last as u32).to_le_bytes());
    let mut entries = raw[1024..1024 + 16384].to_vec();
    entries[32..40].copy_from_slice(&((MIB / sector) as u64).to_le_bytes());
    entries[40..48].copy_from_slice(&((2 * MIB / sector - 1) as u64).to_le_bytes());
    let tail = disk.len() - sector;
    for (offset, table_offset, current, other, table) in [
        (sector, 2 * sector, 1, last, 2),
        (tail, tail - 16384, last, 1, backup),
    ] {
        disk[table_offset..table_offset + 16384].copy_from_slice(&entries);
        let h = &mut disk[offset..offset + 92];
        h.copy_from_slice(&raw[512..512 + 92]);
        for (start, value) in [
            (24, current),
            (32, other),
            (40, (MIB / sector) as u64),
            (48, backup - 1),
            (72, table),
        ] {
            h[start..start + 8].copy_from_slice(&value.to_le_bytes());
        }
        h[88..92].copy_from_slice(&crc32fast::hash(&entries).to_le_bytes());
        h[16..20].fill(0);
        let crc = crc32fast::hash(h);
        h[16..20].copy_from_slice(&crc.to_le_bytes());
    }
    disk
}

#[test]
fn raw_4096_byte_gpt_and_sparse_vhdx_past_a_bitmap_slot() {
    let dir = tempfile::tempdir().unwrap();
    let raw = gpt(&dir.path().join("source.img"));
    let path = dir.path().join("sector4096.img");
    let large_sectors = repack_gpt(&raw, 4096, raw.len() as u64);
    fs::write(&path, &large_sectors).unwrap();
    assert_protected(&path, &large_sectors, PartitionTable::Gpt, 4096);

    let size = 4100 * MIB as u64;
    let mut image = vhdx(&repack_gpt(&raw, 512, size), false, 512);
    image[3 * MIB + K64 + 16..3 * MIB + K64 + 24].copy_from_slice(&size.to_le_bytes());
    let last = 2 * MIB + (4099 + 1) * 8;
    image.copy_within(2 * MIB + 24..2 * MIB + 32, last);
    image[2 * MIB + 24..2 * MIB + 32].fill(0);
    let path = dir.path().join("sparse.vhdx");
    fs::write(&path, &image).unwrap();
    let disk = inspect_image(&path).unwrap();
    assert_eq!(disk.size_bytes, size);
    assert_eq!(disk.partitions[0].name, "Résumé Ω");
    assert_eq!(disk.partitions[0].start_bytes, MIB as u64);
}
