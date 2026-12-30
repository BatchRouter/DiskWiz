//! Read only the sectors needed to describe an existing image. Never attach a
//! volume, follow a VHDX parent, replay a log or ask a filesystem to probe it.
mod gpt;
mod vhdx;

use crate::{Disk, DiskWizError, Extent, Partition, PartitionTable};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

type Result<T> = std::result::Result<T, DiskWizError>;

struct Layout {
    sector: u32,
    table: PartitionTable,
    partitions: Vec<Partition>,
    usable: Option<Extent>,
}

/// Inspect a local, regular .img or .vhdx file without mounting or changing it.
/// Raw MBR has no sector-size field and is interpreted as 512-byte sectors.
pub fn inspect_image(path: &Path) -> Result<Disk> {
    inspect_layout(path).map(|(disk, _)| disk)
}

pub(crate) fn inspect_layout(path: &Path) -> Result<(Disk, Option<Extent>)> {
    let vhdx = match path.extension() {
        Some(e) if e.eq_ignore_ascii_case("vhdx") => true,
        Some(e) if e.eq_ignore_ascii_case("img") => false,
        _ => return Err(DiskWizError::new("Choose a .img or .vhdx file")),
    };
    let name = path
        .file_name()
        .ok_or_else(|| DiskWizError::new("Missing image file name"))?;
    if path.to_string_lossy().chars().any(char::is_control)
        || !path
            .as_os_str()
            .as_encoded_bytes()
            .ends_with(name.as_encoded_bytes())
    {
        return Err(DiskWizError::new("Invalid image file name"));
    }
    #[cfg(windows)]
    crate::image::validate_windows_path(path, false)?;
    let original = fs::symlink_metadata(path)?;
    if !original.is_file() {
        return Err(DiskWizError::new("Choose a regular image file"));
    }
    let resolved = path.canonicalize()?;
    #[cfg(windows)]
    crate::image::validate_windows_path(&resolved, true)?;
    #[cfg(unix)]
    if ["/dev", "/sys", "/proc"]
        .iter()
        .any(|root| resolved.starts_with(root))
    {
        return Err(DiskWizError::new(
            "Choose a file outside device and kernel folders",
        ));
    }
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ only, FILE_FLAG_OPEN_REPARSE_POINT
        options.share_mode(1).custom_flags(0x0020_0000);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut file = options.open(&resolved)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(DiskWizError::new("Image must be a regular file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (original.dev(), original.ino()) != (meta.dev(), meta.ino()) {
            return Err(DiskWizError::new("The image file changed while opening"));
        }
    }
    let (size_bytes, model, parsed) = if vhdx {
        let mut container = vhdx::Vhdx::open(&mut file, meta.len())?;
        let size = container.size;
        let sector = container.sector;
        let model = if container.fixed {
            "Fixed VHDX"
        } else {
            "Dynamic VHDX"
        };
        (size, model, layout(&mut container, size, Some(sector))?)
    } else {
        (meta.len(), "Raw IMG", layout(&mut file, meta.len(), None)?)
    };
    let after = file.metadata()?;
    if after.len() != meta.len() || after.modified().ok() != meta.modified().ok() {
        return Err(DiskWizError::new("The image changed during inspection"));
    }
    let disk = Disk {
        device_token: None,
        id: format!("image:{}", resolved.display()),
        name: name.to_string_lossy().into_owned(),
        model: Some(model.into()),
        media_type: Some("Disk image".into()),
        bus: None,
        size_bytes,
        logical_sector_size: parsed.sector,
        table: parsed.table,
        partitions: parsed.partitions,
        read_only: true,
    };
    Ok((disk, parsed.usable))
}

pub(crate) fn inspect_raw(file: &mut File) -> Result<(u32, PartitionTable, Vec<Partition>)> {
    let size = file.metadata()?.len();
    let parsed = layout(file, size, None)?;
    Ok((parsed.sector, parsed.table, parsed.partitions))
}

trait Source {
    fn read_at(&mut self, offset: u64, length: usize) -> Result<Vec<u8>>;
}

impl Source for File {
    fn read_at(&mut self, offset: u64, length: usize) -> Result<Vec<u8>> {
        self.seek(SeekFrom::Start(offset))?;
        let mut bytes = vec![0; length];
        self.read_exact(&mut bytes)?;
        Ok(bytes)
    }
}

// Callers only decode fixed offsets within fully read records.
fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes(b[i..i + 2].try_into().unwrap())
}
fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}
fn u64_at(b: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(b[i..i + 8].try_into().unwrap())
}

fn layout(src: &mut impl Source, size: u64, known_sector: Option<u32>) -> Result<Layout> {
    if size < 1024 || !size.is_multiple_of(512) {
        return Err(DiskWizError::new(
            "Image is truncated or not sector aligned",
        ));
    }
    let boot = src.read_at(0, 512)?;
    if boot.starts_with(b"vhdxfile") || boot[510..] != [0x55, 0xaa] {
        return Err(DiskWizError::new(
            "No valid GPT or MBR signature found in the image",
        ));
    }
    let entries = &boot[446..510];
    let protective = entries.as_chunks::<16>().0.iter().any(|e| e[4] == 0xee);
    // A protective MBR is never a fallback MBR. Conversely, never display
    // stale MBR entries from a disk whose GPT protective record is damaged.
    let mut sector = known_sector.unwrap_or(512);
    if known_sector.is_none()
        && size >= 8192
        && size.is_multiple_of(4096)
        && src.read_at(512, 8)? != b"EFI PART"
        && src.read_at(4096, 8)? == b"EFI PART"
    {
        sector = 4096;
    }
    let blocks = size / u64::from(sector);
    let (table, mut partitions, usable) = if protective {
        if entries[0] != 0
            || entries[4] != 0xee
            || u32_at(entries, 8) != 1
            || u64::from(u32_at(entries, 12)) != (blocks - 1).min(u64::from(u32::MAX))
            || entries[16..].iter().any(|&v| v != 0)
        {
            return Err(DiskWizError::new(
                "Invalid protective MBR or unsupported hybrid GPT",
            ));
        }
        let (partitions, usable) = gpt::partitions(src, blocks, u64::from(sector))?;
        (PartitionTable::Gpt, partitions, Some(usable))
    } else {
        if src.read_at(u64::from(sector), 8)? == b"EFI PART"
            || src.read_at(size - u64::from(sector), 8)? == b"EFI PART"
        {
            return Err(DiskWizError::new("GPT protective MBR is missing"));
        }
        (
            PartitionTable::Mbr,
            mbr(entries, blocks, u64::from(sector))?,
            None,
        )
    };
    partitions.sort_unstable_by_key(|p| p.start_bytes);
    if partitions
        .windows(2)
        .any(|p| p[0].start_bytes + p[0].size_bytes > p[1].start_bytes)
    {
        return Err(DiskWizError::new("Overlapping partitions in image"));
    }
    Ok(Layout {
        sector,
        table,
        partitions,
        usable,
    })
}

fn mbr(entries: &[u8], blocks: u64, sector: u64) -> Result<Vec<Partition>> {
    let mut parts = Vec::new();
    let mut active = false;
    for (i, e) in entries.as_chunks::<16>().0.iter().enumerate() {
        if *e == [0; 16] {
            continue;
        }
        let start = u64::from(u32_at(e, 8));
        let count = u64::from(u32_at(e, 12));
        if !matches!(e[0], 0 | 0x80)
            || (active && e[0] == 0x80)
            || e[4] == 0
            || start == 0
            || count == 0
            || start + count > blocks.min(1 << 32)
        {
            return Err(DiskWizError::new("Invalid MBR partition entry or extent"));
        }
        active |= e[0] == 0x80;
        if matches!(e[4], 0x05 | 0x0f | 0x85) {
            return Err(DiskWizError::new("Extended MBR partitions are unsupported"));
        }
        parts.push(partition(
            format!("mbr-{}", i + 1),
            format!("Partition {} (0x{:02X})", i + 1, e[4]),
            start * sector,
            count * sector,
        ));
    }
    if parts.is_empty() {
        return Err(DiskWizError::new("No MBR partitions found in the image"));
    }
    Ok(parts)
}

fn partition(id: String, name: String, start_bytes: u64, size_bytes: u64) -> Partition {
    Partition {
        partition_token: None,
        write_blocked: false,
        id,
        name,
        start_bytes,
        size_bytes,
        filesystem: None,
        mount_points: Vec::new(),
        protected: true,
        protection_reason: Some("Existing image opened for read-only inspection".into()),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Plan, create_image};
    use std::io::Write;

    #[test]
    fn inspected_gpt_preserves_the_actual_usable_range_on_both_sides() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("custom.img");
        let size = 8 * 1024 * 1024;
        create_image(&path, &Plan::new_image(size).unwrap()).unwrap();
        for (first, last) in [(34_u64, 16_000_u64), (4096, 12_345)] {
            let mut file = File::options().read(true).write(true).open(&path).unwrap();
            for offset in [512, size - 512] {
                let mut h = file.read_at(offset, 92).unwrap();
                h[40..48].copy_from_slice(&first.to_le_bytes());
                h[48..56].copy_from_slice(&last.to_le_bytes());
                h[16..20].fill(0);
                let crc = crc32fast::hash(&h);
                h[16..20].copy_from_slice(&crc.to_le_bytes());
                file.seek(SeekFrom::Start(offset)).unwrap();
                file.write_all(&h).unwrap();
            }
            drop(file);
            let (disk, usable) = inspect_layout(&path).unwrap();
            assert_eq!(
                usable,
                Some(Extent {
                    start_bytes: first * 512,
                    size_bytes: (last - first + 1) * 512
                })
            );
            let plan = Plan::inspected(disk, usable).unwrap();
            assert_eq!(plan.usable_extent(), usable);
            assert_eq!(plan.free_extents(), vec![usable.unwrap()]);
        }
    }
}
