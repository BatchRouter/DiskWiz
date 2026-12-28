use super::{DiskWizError, Extent, Partition, Result, Source, partition, u32_at, u64_at};
use std::collections::HashSet;
use uuid::Uuid;

// UEFI §5.3.2 and §5.3.3. Keep the amount of data an untrusted header
// can ask us to read bounded, independently of the size of the image.
const MAX_ENTRIES: u32 = 4096;
const MAX_TABLE_BYTES: u64 = 4 * 1024 * 1024;

pub(super) fn partitions(
    src: &mut impl Source,
    blocks: u64,
    sector: u64,
) -> Result<(Vec<Partition>, Extent)> {
    if blocks < 4 {
        return Err(DiskWizError::new("Truncated GPT image"));
    }
    let last = blocks - 1;
    let primary = header(src, sector, 1, last)?;
    let backup = header(src, sector, last, 1)?;
    if primary[40..72] != backup[40..72] || primary[80..92] != backup[80..92] {
        return Err(DiskWizError::new("GPT headers disagree"));
    }
    let first_usable = u64_at(&primary, 40);
    let last_usable = u64_at(&primary, 48);
    let first_table = u64_at(&primary, 72);
    let second_table = u64_at(&backup, 72);
    let count = u32_at(&primary, 80);
    let width = u32_at(&primary, 84);
    let bytes = u64::from(count) * u64::from(width);
    if !(1..=MAX_ENTRIES).contains(&count)
        || width < 128
        || !width.is_power_of_two()
        || bytes > MAX_TABLE_BYTES
    {
        return Err(DiskWizError::new(
            "Invalid or oversized GPT partition array",
        ));
    }
    // Reserve at least 16 KiB for each array, even if fewer entries are in use.
    let reserved = bytes.max(16 * 1024).div_ceil(sector);
    if primary[56..72] == [0; 16]
        || first_table < 2
        || first_table >= first_usable
        || first_usable > last_usable
        || last_usable >= second_table
        || second_table >= last
        || first_usable - first_table < reserved
        || last - second_table < reserved
    {
        return Err(DiskWizError::new(
            "Invalid GPT metadata or usable sector range",
        ));
    }
    let array = src.read_at(first_table * sector, bytes as usize)?;
    if crc32fast::hash(&array) != u32_at(&primary, 88)
        || array != src.read_at(second_table * sector, bytes as usize)?
    {
        return Err(DiskWizError::new(
            "GPT partition array checksum or backup mismatch",
        ));
    }

    let mut ids = HashSet::new();
    let mut parts = Vec::new();
    for entry in array.chunks_exact(width as usize) {
        if entry[..16] == [0; 16] {
            continue;
        }
        let id = Uuid::from_bytes_le(entry[16..32].try_into().unwrap());
        let start = u64_at(entry, 32);
        let end = u64_at(entry, 40);
        if id.is_nil()
            || !ids.insert(id)
            || start < first_usable
            || start > end
            || end > last_usable
        {
            return Err(DiskWizError::new(
                "Invalid GPT partition identity or extent",
            ));
        }
        let label = entry[56..128]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_le_bytes(pair))
            .take_while(|&unit| unit != 0);
        let name: String = char::decode_utf16(label)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .filter(|c| !c.is_control())
            .collect();
        parts.push(partition(
            id.to_string(),
            name,
            start * sector,
            (end - start + 1) * sector,
        ));
    }
    let usable = Extent {
        start_bytes: first_usable * sector,
        size_bytes: (last_usable - first_usable + 1) * sector,
    };
    Ok((parts, usable))
}

fn header(src: &mut impl Source, sector: u64, current: u64, alternate: u64) -> Result<Vec<u8>> {
    let mut h = src.read_at(current * sector, sector as usize)?;
    let size = u32_at(&h, 12) as usize;
    if &h[..8] != b"EFI PART"
        || u32_at(&h, 8) != 0x0001_0000
        || !(92..=h.len()).contains(&size)
        || u32_at(&h, 20) != 0
        || u64_at(&h, 24) != current
        || u64_at(&h, 32) != alternate
    {
        return Err(DiskWizError::new("Invalid or missing GPT header"));
    }
    let crc = u32_at(&h, 16);
    h[16..20].fill(0);
    if crc32fast::hash(&h[..size]) != crc {
        return Err(DiskWizError::new("Invalid GPT header checksum"));
    }
    Ok(h)
}
