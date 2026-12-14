use crate::plan::{GPT_ENTRIES, GPT_ENTRY_SIZE, gpt_table_sectors};
use crate::{DiskWizError, Plan};
use std::fs::{File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::Path;
use uuid::Uuid;

const SECTOR: usize = 512;
const BASIC_DATA: Uuid = Uuid::from_u128(0xebd0a0a2_b9e5_4433_87c0_68b6b72699c7);

pub fn write_plan(path: &Path, plan: &Plan) -> Result<(), DiskWizError> {
    let json = plan.export_json()?;
    let mut file = new_output(path, "json")?;
    let result = writeln!(file, "{json}").and_then(|()| file.sync_all());
    finish_write(result, path)
}

pub fn create_image(path: &Path, plan: &Plan) -> Result<(), DiskWizError> {
    if !plan.is_image() {
        return Err(DiskWizError::new(
            "A new image requires a plan created for an empty GPT image",
        ));
    }
    let disk = plan.disk();
    let sector = SECTOR as u64;
    let last_lba = disk.size_bytes / sector - 1;
    let table_sectors = gpt_table_sectors(sector);
    let primary_table_lba = 2;
    let backup_table_lba = last_lba - table_sectors;
    let usable = plan
        .usable_extent()
        .expect("new GPT image has usable sectors");
    let last_usable = (usable.start_bytes + usable.size_bytes) / sector - 1;
    let mut entries = [[0u8; GPT_ENTRY_SIZE]; GPT_ENTRIES];
    for (partition, entry) in disk.partitions.iter().zip(entries.iter_mut()) {
        entry[..16].copy_from_slice(&BASIC_DATA.to_bytes_le());
        entry[16..32].copy_from_slice(&Uuid::new_v4().to_bytes_le());
        let start_lba = partition.start_bytes / sector;
        let end_lba = (partition.start_bytes + partition.size_bytes) / sector - 1;
        entry[32..40].copy_from_slice(&start_lba.to_le_bytes());
        entry[40..48].copy_from_slice(&end_lba.to_le_bytes());
        for (code_unit, field) in partition
            .name
            .encode_utf16()
            .zip(entry[56..].as_chunks_mut::<2>().0)
        {
            field.copy_from_slice(&code_unit.to_le_bytes());
        }
    }

    let entries = entries.as_flattened();
    let layout = HeaderLayout {
        first_usable: usable.start_bytes / sector,
        last_usable,
        disk_guid: Uuid::new_v4(),
        table_crc: crc32fast::hash(entries),
    };
    let primary = layout.header(1, last_lba, primary_table_lba);
    let backup = layout.header(last_lba, 1, backup_table_lba);
    let mbr = protective_mbr(last_lba);
    let mut file = new_output(path, "img")?;
    let result = (|| {
        file.set_len(disk.size_bytes)?;
        file.write_all(&mbr)?;
        file.write_all(&primary)?;
        file.write_all(entries)?;
        file.seek(SeekFrom::Start(backup_table_lba * sector))?;
        file.write_all(entries)?;
        file.write_all(&backup)?;
        file.sync_all()
    })();
    finish_write(result, path)
}

struct HeaderLayout {
    first_usable: u64,
    last_usable: u64,
    disk_guid: Uuid,
    table_crc: u32,
}

impl HeaderLayout {
    fn header(&self, current: u64, alternate: u64, table: u64) -> [u8; SECTOR] {
        let header_size: u32 = 92;
        let mut header = [0; SECTOR];
        header[..8].copy_from_slice(b"EFI PART");
        header[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        header[12..16].copy_from_slice(&header_size.to_le_bytes());
        header[24..32].copy_from_slice(&current.to_le_bytes());
        header[32..40].copy_from_slice(&alternate.to_le_bytes());
        header[40..48].copy_from_slice(&self.first_usable.to_le_bytes());
        header[48..56].copy_from_slice(&self.last_usable.to_le_bytes());
        header[56..72].copy_from_slice(&self.disk_guid.to_bytes_le());
        header[72..80].copy_from_slice(&table.to_le_bytes());
        header[80..84].copy_from_slice(&(GPT_ENTRIES as u32).to_le_bytes());
        header[84..88].copy_from_slice(&(GPT_ENTRY_SIZE as u32).to_le_bytes());
        header[88..92].copy_from_slice(&self.table_crc.to_le_bytes());
        let crc = crc32fast::hash(&header[..header_size as usize]);
        header[16..20].copy_from_slice(&crc.to_le_bytes());
        header
    }
}

fn protective_mbr(last_lba: u64) -> [u8; SECTOR] {
    let mut record = [0; SECTOR];
    record[447..450].copy_from_slice(&[0x00, 0x02, 0x00]);
    record[450] = 0xee;
    record[451..454].copy_from_slice(&[0xff; 3]);
    record[454..458].copy_from_slice(&1u32.to_le_bytes());
    record[458..462].copy_from_slice(&(last_lba.min(u64::from(u32::MAX)) as u32).to_le_bytes());
    record[510..].copy_from_slice(&[0x55, 0xaa]);
    record
}

fn new_output(path: &Path, expected_extension: &str) -> Result<File, DiskWizError> {
    let Some(extension) = path.extension() else {
        return Err(DiskWizError::new(format!(
            "Output must be a new .{expected_extension} file"
        )));
    };
    if !extension.eq_ignore_ascii_case(expected_extension) {
        return Err(DiskWizError::new(format!(
            "Output must be a new .{expected_extension} file"
        )));
    }
    #[cfg(windows)]
    validate_windows_path(path, false)?;

    let folder = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .canonicalize()?;
    #[cfg(windows)]
    validate_windows_path(&folder, true)?;
    #[cfg(unix)]
    if ["/dev", "/proc", "/sys"]
        .iter()
        .any(|root| folder.starts_with(root))
    {
        return Err(DiskWizError::new(
            "Choose a regular file outside device and kernel folders",
        ));
    }

    let name = path
        .file_name()
        .ok_or_else(|| DiskWizError::new("Output requires a file name"))?;
    let destination = folder.join(name);
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(|error| DiskWizError::new(format!("Couldn't create {}: {error}", path.display())))
}

fn finish_write(result: io::Result<()>, path: &Path) -> Result<(), DiskWizError> {
    result.map_err(|error| {
        DiskWizError::new(format!(
            "Writing {} failed and may have left an incomplete new file: {error}",
            path.display()
        ))
    })
}

#[cfg(windows)]
fn validate_windows_path(path: &Path, canonical: bool) -> Result<(), DiskWizError> {
    use std::path::{Component, Prefix};

    for component in path.components() {
        let valid = match component {
            Component::Prefix(prefix) => match prefix.kind() {
                Prefix::Disk(_) => path.is_absolute(),
                Prefix::VerbatimDisk(_) => canonical,
                _ => false,
            },
            Component::Normal(name) => {
                let name = name.to_string_lossy();
                let stem = name
                    .split('.')
                    .next()
                    .unwrap_or("")
                    .trim_end_matches(' ')
                    .to_ascii_uppercase();
                let named_device = matches!(
                    stem.as_str(),
                    "CON" | "NUL" | "AUX" | "PRN" | "CONIN$" | "CONOUT$"
                ) || ["COM", "LPT"].iter().any(|prefix| {
                    stem.strip_prefix(prefix).is_some_and(|number| {
                        matches!(
                            number,
                            "0" | "1"
                                | "2"
                                | "3"
                                | "4"
                                | "5"
                                | "6"
                                | "7"
                                | "8"
                                | "9"
                                | "¹"
                                | "²"
                                | "³"
                        )
                    })
                });
                !named_device
                    && !name.ends_with([' ', '.'])
                    && !name.contains([':', '"', '<', '>', '|', '?', '*'])
            }
            _ => true,
        };
        if !valid {
            return Err(DiskWizError::new(
                "Output must be a normal file on a local drive",
            ));
        }
    }
    Ok(())
}
