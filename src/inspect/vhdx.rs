//! MS-VHDX v1, fixed and dynamic. Only map blocks requested by the partition
//! reader. A large virtual disk therefore costs no more memory than a small one.
use super::{DiskWizError, File, Result, Source, u16_at, u32_at, u64_at};
use std::collections::HashMap;
use std::ops::Range;
use uuid::Uuid;

const MIB: u64 = 1 << 20;
const TABLE: usize = 64 * 1024;
const BAT: Uuid = Uuid::from_u128(0x2dc27766_f623_4200_9d64_115e9bfd4a08);
const METADATA: Uuid = Uuid::from_u128(0x8b7ca206_4790_4b9a_b8fe_575f050f886e);
const PARAMETERS: Uuid = Uuid::from_u128(0xcaa16737_fa36_4d43_b3b6_33f0aa44e76b);
const SIZE: Uuid = Uuid::from_u128(0x2fa54224_cd1b_4876_b211_5dbed83bf4b8);
const ID: Uuid = Uuid::from_u128(0xbeca12ab_b2e6_4523_93ef_c309e000c746);
const LOGICAL: Uuid = Uuid::from_u128(0x8141bf1d_a96f_4709_ba47_f233a8faab5f);
const PHYSICAL: Uuid = Uuid::from_u128(0xcda348c7_445d_4471_9cc9_e9885251c556);
const PARENT: Uuid = Uuid::from_u128(0xa8d35f2d_b30b_454d_abf7_d3d84834ab0c);

pub(super) struct Vhdx<'a> {
    file: &'a mut File,
    length: u64,
    reserved: Vec<Range<u64>>,
    bat: u64,
    block: u64,
    ratio: u64,
    pub(super) size: u64,
    pub(super) sector: u32,
    pub(super) fixed: bool,
}

impl<'a> Vhdx<'a> {
    pub(super) fn open(file: &'a mut File, length: u64) -> Result<Self> {
        if length < MIB || file.read_at(0, 8)? != b"vhdxfile" {
            return Err(DiskWizError::new("Invalid VHDX file signature or length"));
        }
        let log = log_range(file)?;
        let regions = region_table(file)?;
        let count = u32_at(&regions, 8) as usize;
        if count > 2047 {
            return Err(DiskWizError::new("Invalid VHDX region count"));
        }
        let mut reserved = vec![log];
        let mut ranges = HashMap::new();
        for entry in regions[16..].as_chunks::<32>().0.iter().take(count) {
            let id = Uuid::from_bytes_le(entry[..16].try_into().unwrap());
            if u32_at(entry, 28) & 1 != 0 && !matches!(id, BAT | METADATA) {
                return Err(DiskWizError::new("Unknown required VHDX region"));
            }
            let range = extent(u64_at(entry, 16), u32_at(entry, 24))?;
            if ranges.insert(id, range.clone()).is_some() {
                return Err(DiskWizError::new("Duplicate VHDX region"));
            }
            reserved.push(range);
        }
        check_ranges(&mut reserved, MIB, length)?;
        let bat = ranges
            .get(&BAT)
            .ok_or_else(|| DiskWizError::new("Missing VHDX BAT"))?;
        let meta = ranges
            .get(&METADATA)
            .ok_or_else(|| DiskWizError::new("Missing VHDX metadata"))?;
        let items = metadata(file, meta)?;
        let flags = u32_at(&items[&PARAMETERS], 4);
        if flags & 2 != 0 {
            return Err(DiskWizError::new(
                "Differencing VHDX images are unsupported",
            ));
        }
        let size = u64_at(&items[&SIZE], 0);
        let sector = u32_at(&items[&LOGICAL], 0);
        let block = u64::from(u32_at(&items[&PARAMETERS], 0));
        if !matches!(sector, 512 | 4096)
            || !matches!(u32_at(&items[&PHYSICAL], 0), 512 | 4096)
            || !(1..=1 << 46).contains(&size)
            || !size.is_multiple_of(u64::from(sector))
            || !(MIB..=256 * MIB).contains(&block)
            || !block.is_power_of_two()
        {
            return Err(DiskWizError::new("Invalid VHDX geometry"));
        }
        // MS-VHDX §2.5. Each completed chunk before the last payload
        // block contributes one intervening sector bitmap entry.
        let ratio = (1 << 23) * u64::from(sector) / block;
        let blocks = size.div_ceil(block);
        if (blocks + (blocks - 1) / ratio) * 8 > bat.end - bat.start {
            return Err(DiskWizError::new("Truncated VHDX block allocation table"));
        }
        Ok(Self {
            file,
            length,
            reserved,
            bat: bat.start,
            block,
            ratio,
            size,
            sector,
            fixed: flags & 1 != 0,
        })
    }
}

impl Source for Vhdx<'_> {
    fn read_at(&mut self, mut offset: u64, length: usize) -> Result<Vec<u8>> {
        if offset > self.size || length as u64 > self.size - offset {
            return Err(DiskWizError::new("Read beyond virtual disk"));
        }
        let mut data = vec![0; length];
        let mut remaining = &mut data[..];
        while !remaining.is_empty() {
            let index = offset / self.block;
            let within = offset % self.block;
            let len = remaining.len().min((self.block - within) as usize);
            let entry = self
                .file
                .read_at(self.bat + 8 * (index + index / self.ratio), 8)?;
            let raw = u64_at(&entry, 0);
            match raw & 7 {
                // MS-VHDX §2.5.1 permits zero reads for unallocated,
                // undefined, zero and unmapped non-differencing blocks.
                0..=3 => (),
                6 => {
                    let start = raw & !(MIB - 1);
                    let end = start
                        .checked_add(self.block)
                        .filter(|&end| end <= self.length)
                        .ok_or_else(|| DiskWizError::new("VHDX block outside the image"))?;
                    if start < MIB || self.reserved.iter().any(|r| r.start < end && r.end > start) {
                        return Err(DiskWizError::new("VHDX block overlaps metadata"));
                    }
                    remaining[..len].copy_from_slice(&self.file.read_at(start + within, len)?);
                }
                _ => return Err(DiskWizError::new("Unsupported or damaged VHDX block state")),
            }
            remaining = &mut remaining[len..];
            offset += len as u64;
        }
        Ok(data)
    }
}

fn extent(start: u64, length: u32) -> Result<Range<u64>> {
    let length = u64::from(length);
    if length == 0 || !length.is_multiple_of(MIB) || !start.is_multiple_of(MIB) {
        return Err(DiskWizError::new("Invalid VHDX region alignment or length"));
    }
    let end = start
        .checked_add(length)
        .ok_or_else(|| DiskWizError::new("VHDX region overflow"))?;
    Ok(start..end)
}

fn check_ranges(ranges: &mut [Range<u64>], mut first: u64, limit: u64) -> Result<()> {
    ranges.sort_unstable_by_key(|r| r.start);
    for range in ranges {
        if range.start < first || range.end > limit {
            return Err(DiskWizError::new(
                "Overlapping or out-of-bounds VHDX metadata",
            ));
        }
        first = range.end;
    }
    Ok(())
}

fn valid(record: &mut [u8], signature: &[u8]) -> bool {
    let checksum = u32_at(record, 4);
    record[4..8].fill(0);
    record.starts_with(signature) && crc32c::crc32c(record) == checksum
}

// MS-VHDX §2.2.2. Select by checksum and sequence *before* checking log
// status. A clean older header must never mask a dirty current one.
fn log_range(file: &mut File) -> Result<Range<u64>> {
    let mut a = file.read_at(65536, 4096)?;
    let mut b = file.read_at(131072, 4096)?;
    let h = match (valid(&mut a, b"head"), valid(&mut b, b"head")) {
        (true, false) => a,
        (false, true) => b,
        (true, true) if u64_at(&a, 8) > u64_at(&b, 8) => a,
        (true, true) if u64_at(&a, 8) < u64_at(&b, 8) => b,
        _ => return Err(DiskWizError::new("No unique valid VHDX header")),
    };
    if u16_at(&h, 66) != 1 {
        return Err(DiskWizError::new("Unsupported VHDX version"));
    }
    if h[48..64] != [0; 16] {
        return Err(DiskWizError::new(
            "VHDX has a pending log. Close it cleanly before inspection.",
        ));
    }
    extent(u64_at(&h, 72), u32_at(&h, 68))
}

fn region_table(file: &mut File) -> Result<Vec<u8>> {
    let mut a = file.read_at(196608, TABLE)?;
    let mut b = file.read_at(262144, TABLE)?;
    match (valid(&mut a, b"regi"), valid(&mut b, b"regi")) {
        (true, true) if a != b => Err(DiskWizError::new("VHDX region tables disagree")),
        (true, _) => Ok(a),
        (_, true) => Ok(b),
        _ => Err(DiskWizError::new("No valid VHDX region table")),
    }
}

fn metadata(file: &mut File, region: &Range<u64>) -> Result<HashMap<Uuid, Vec<u8>>> {
    let table = file.read_at(region.start, TABLE)?;
    let count = usize::from(u16_at(&table, 10));
    if !table.starts_with(b"metadata") || count > 2047 {
        return Err(DiskWizError::new("Invalid VHDX metadata table"));
    }
    let required = [
        (PARAMETERS, 8),
        (SIZE, 8),
        (ID, 16),
        (LOGICAL, 4),
        (PHYSICAL, 4),
    ];
    let mut items = HashMap::new();
    let mut ranges = Vec::new();
    for entry in table[32..].as_chunks::<32>().0.iter().take(count) {
        let id = Uuid::from_bytes_le(entry[..16].try_into().unwrap());
        let offset = u64::from(u32_at(entry, 16));
        let length = u64::from(u32_at(entry, 20));
        let flags = u32_at(entry, 24);
        if length > MIB || (length == 0 && offset != 0) {
            return Err(DiskWizError::new("Invalid VHDX metadata length"));
        }
        if length > 0 {
            ranges.push(offset..offset + length);
        }
        if id == PARENT {
            return Err(DiskWizError::new(
                "Differencing VHDX images are unsupported",
            ));
        }
        if let Some(&(_, expected)) = required
            .iter()
            .find(|&&(key, _)| id == key && flags & 1 == 0)
        {
            if length != expected || items.insert(id, offset).is_some() {
                return Err(DiskWizError::new("Invalid or duplicate VHDX metadata item"));
            }
        } else if flags & 4 != 0 {
            return Err(DiskWizError::new("Unknown required VHDX metadata"));
        }
    }
    check_ranges(&mut ranges, TABLE as u64, region.end - region.start)?;
    required
        .into_iter()
        .map(|(id, length)| {
            let offset = items
                .get(&id)
                .ok_or_else(|| DiskWizError::new("Missing required VHDX metadata"))?;
            Ok((id, file.read_at(region.start + offset, length as usize)?))
        })
        .collect()
}
