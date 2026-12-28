use crate::plan::{GPT_ENTRIES, GPT_ENTRY_SIZE, gpt_table_sectors};
use crate::{DiskWizError, Plan};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;
use uuid::Uuid;

const SECTOR: usize = 512;
const BASIC_DATA: Uuid = Uuid::from_u128(0xebd0a0a2_b9e5_4433_87c0_68b6b72699c7);

pub fn write_plan(path: &Path, plan: &Plan) -> Result<(), DiskWizError> {
    let json = plan.export_json()?;
    let destination = new_output(path, "json")?;
    save_new(&destination, |file| writeln!(file, "{json}"), |_| Ok(()))
        .map_err(|error| output_error(path, error))
}

pub fn create_image(path: &Path, plan: &Plan) -> Result<(), DiskWizError> {
    write_image(path, plan, None)
}

pub(crate) fn create_reviewed_image(
    path: &Path,
    plan: &Plan,
    resolved: &Path,
) -> Result<(), DiskWizError> {
    write_image(path, plan, Some(resolved))
}

fn write_image(path: &Path, plan: &Plan, reviewed: Option<&Path>) -> Result<(), DiskWizError> {
    if !plan.is_image() {
        return Err(DiskWizError::new(
            "A new image requires a plan created for an empty GPT image",
        ));
    }
    let (destination, _) = check_image_output(path, plan.disk().size_bytes)?;
    if reviewed.is_some_and(|approved| approved != destination) {
        return Err(DiskWizError::new(
            "The image destination changed. Review the output location again.",
        ));
    }
    let image = ImageMetadata::new(plan);
    save_new(
        &destination,
        |file| image.write(file),
        |file| image.verify(file),
    )
    .map_err(|error| output_error(path, error))
}

struct ImageMetadata<'a> {
    plan: &'a Plan,
    mbr: [u8; SECTOR],
    primary: [u8; SECTOR],
    backup: [u8; SECTOR],
    entries: [[u8; GPT_ENTRY_SIZE]; GPT_ENTRIES],
}

impl<'a> ImageMetadata<'a> {
    fn new(plan: &'a Plan) -> Self {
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

        let layout = HeaderLayout {
            first_usable: usable.start_bytes / sector,
            last_usable,
            disk_guid: Uuid::new_v4(),
            table_crc: crc32fast::hash(entries.as_flattened()),
        };
        let primary = layout.header(1, last_lba, primary_table_lba);
        let backup = layout.header(last_lba, 1, backup_table_lba);
        let mbr = protective_mbr(last_lba);
        Self {
            plan,
            mbr,
            primary,
            backup,
            entries,
        }
    }

    fn write(&self, file: &mut File) -> io::Result<()> {
        file.set_len(self.plan.disk().size_bytes)?;
        file.write_all(&self.mbr)?;
        file.write_all(&self.primary)?;
        let entries = self.entries.as_flattened();
        file.write_all(entries)?;
        file.seek(SeekFrom::End(-((entries.len() + SECTOR) as i64)))?;
        file.write_all(entries)?;
        file.write_all(&self.backup)
    }

    fn verify(&self, file: &mut File) -> io::Result<()> {
        let disk = self.plan.disk();
        if file.metadata()?.len() != disk.size_bytes {
            return Err(io::Error::other("The file length differs from the plan."));
        }

        // Compare every metadata byte, including the freshly generated GUIDs.
        // Never use offsets from the draft to locate the expected copies.
        let entries = self.entries.as_flattened();
        let backup_offset = disk.size_bytes - SECTOR as u64;
        let mut buffer = vec![0; entries.len()];
        for (offset, expected, label) in [
            (0, self.mbr.as_slice(), "protective MBR"),
            (SECTOR as u64, &self.primary, "primary GPT header"),
            (2 * SECTOR as u64, entries, "primary GPT table"),
            (
                backup_offset - entries.len() as u64,
                entries,
                "backup GPT table",
            ),
            (backup_offset, &self.backup, "backup GPT header"),
        ] {
            file.seek(SeekFrom::Start(offset))?;
            let actual = &mut buffer[..expected.len()];
            file.read_exact(actual)?;
            if actual != expected {
                return Err(io::Error::other(format!("The {label} failed readback.")));
            }
        }

        // Independently decode and check both sets of CRCs so an encoder bug
        // cannot pass simply because the generated bytes were written intact.
        file.rewind()?;
        let (sector, table, partitions) =
            crate::inspect::inspect_raw(file).map_err(io::Error::other)?;
        if sector != disk.logical_sector_size
            || table != disk.table
            || partitions.len() != disk.partitions.len()
            || partitions
                .iter()
                .zip(&disk.partitions)
                .any(|(actual, planned)| {
                    actual.start_bytes != planned.start_bytes
                        || actual.size_bytes != planned.size_bytes
                        || actual.name != planned.name
                })
        {
            return Err(io::Error::other("The GPT layout differs from the plan."));
        }
        Ok(())
    }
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

/// Where a new output file may be made: a regular file with the expected extension.
fn new_output(path: &Path, expected_extension: &str) -> Result<PathBuf, DiskWizError> {
    let name = path
        .file_name()
        .ok_or_else(|| DiskWizError::new("Output requires a file name"))?;
    // Path components normalize trailing separators and "/.". Never silently
    // turn a directory request into a file at a different path.
    if !path
        .as_os_str()
        .as_encoded_bytes()
        .ends_with(name.as_encoded_bytes())
        || !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case(expected_extension))
        || path.to_string_lossy().chars().any(char::is_control)
    {
        return Err(DiskWizError::new(format!(
            "Output must be a new .{expected_extension} file"
        )));
    }
    #[cfg(windows)]
    validate_windows_path(path, false)?;

    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let folder = parent.canonicalize().map_err(|error| {
        DiskWizError::new(format!(
            "Couldn't open output folder {}: {error}",
            parent.display()
        ))
    })?;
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

    let destination = folder.join(name);
    // Avoid allocating an entire image for a name that's already taken.
    // Include dangling links, and still enforce exclusivity at publication.
    match fs::symlink_metadata(&destination) {
        Ok(_) => Err(output_error(path, io::ErrorKind::AlreadyExists.into())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(destination),
        Err(error) => Err(output_error(path, error)),
    }
}

/// Query the folder of a validated, resolved output file, even before the file exists.
pub(crate) fn available_space(path: &Path) -> Result<u64, DiskWizError> {
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs2::available_space(folder).map_err(|error| {
        DiskWizError::new(format!(
            "Couldn't check available space in {}. Choose another folder or try again. {error}",
            folder.display()
        ))
    })
}

/// Require the full logical size even if this filesystem supports sparse files.
/// Space can change after review, so every writer repeats this preflight.
pub(crate) fn check_image_output(
    path: &Path,
    required_bytes: u64,
) -> Result<(PathBuf, u64), DiskWizError> {
    let destination = new_output(path, "img")?;
    let available = available_space(&destination)?;
    if available < required_bytes {
        return Err(DiskWizError::new(format!(
            "Not enough space for {}. The image requires {required_bytes} bytes and only {available} bytes are available. Choose another folder or free up space.",
            path.display()
        )));
    }
    Ok((destination, available))
}

fn output_error(path: &Path, error: io::Error) -> DiskWizError {
    if error.kind() == io::ErrorKind::AlreadyExists {
        DiskWizError::new(format!(
            "{} already exists. Choose a new file name.",
            path.display()
        ))
    } else {
        DiskWizError::new(format!("Couldn't create {}: {error}", path.display()))
    }
}

/// Saves a new file whole or not at all, and never over another one.
fn save_new(
    path: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
    verify: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let mut draft = NamedTempFile::new_in(path.parent().expect("resolved output folder"))?;
    write(draft.as_file_mut())?;
    draft.as_file().sync_all()?;
    verify(draft.as_file_mut()).map_err(|error| {
        io::Error::other(format!(
            "Image verification failed. No image was saved. {error}"
        ))
    })?;
    // Refuse filesystems without exclusive publication. A placeholder
    // followed by a replacing rename could clobber a concurrent writer.
    draft.persist_noclobber(path).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(windows)]
pub(crate) fn validate_windows_path(path: &Path, canonical: bool) -> Result<(), DiskWizError> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reviewed_image_requires_the_same_resolved_folder_and_file_name() {
        let folder = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let path = folder.path().join("test.img");
        let plan = Plan::new_image(2 * crate::plan::MIB).unwrap();
        let (reviewed, available) = check_image_output(&path, plan.disk().size_bytes).unwrap();
        assert!(available >= plan.disk().size_bytes);
        assert!(
            check_image_output(&path, u64::MAX)
                .unwrap_err()
                .to_string()
                .contains("Not enough space")
        );
        for changed in [
            other.path().join("test.img"),
            folder.path().join("other.img"),
        ] {
            let error = create_reviewed_image(&changed, &plan, &reviewed).unwrap_err();
            assert!(error.to_string().contains("destination changed"));
        }
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
        assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0);
        create_reviewed_image(&path, &plan, &reviewed).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().len(), plan.disk().size_bytes);
    }

    #[test]
    fn existing_output_is_rejected_before_writing_and_late_arrivals_are_preserved() {
        let folder = tempfile::tempdir().unwrap();
        let output = folder.path().join("test.img");
        let destination = new_output(&output, "img").unwrap();
        let result = save_new(
            &destination,
            |draft| {
                draft.write_all(b"draft")?;
                fs::write(&output, b"concurrent writer")
            },
            |_| Ok(()),
        );
        assert!(result.is_err());
        assert!(new_output(&output, "img").is_err());
        assert_eq!(fs::read(&output).unwrap(), b"concurrent writer");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn failed_write_leaves_neither_a_partial_output_nor_a_draft() {
        let folder = tempfile::tempdir().unwrap();
        let output = folder.path().join("test.json");
        let result = save_new(
            &output,
            |draft| {
                draft.write_all(b"partial")?;
                Err(io::Error::other("simulated failure"))
            },
            |_| panic!("cannot verify a failed write"),
        );
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("simulated failure")
        );
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
    }

    fn expect_verification_failure(
        image: &ImageMetadata<'_>,
        damage: impl FnOnce(&mut File) -> io::Result<()>,
        reason: &str,
    ) {
        let folder = tempfile::tempdir().unwrap();
        let output = folder.path().join("corrupt.img");
        let error = save_new(
            &output,
            |draft| {
                image.write(draft)?;
                damage(draft)
            },
            |draft| {
                assert!(!output.exists());
                image.verify(draft)
            },
        )
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("Image verification failed") && error.contains(reason),
            "{error}"
        );
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
    }

    #[test]
    fn damage_to_length_or_either_gpt_copy_prevents_publication() {
        let size = 2 * crate::plan::MIB;
        let plan = Plan::new_image(size).unwrap();
        let image = ImageMetadata::new(&plan);
        expect_verification_failure(&image, |draft| draft.set_len(size - 1), "file length");
        for (offset, reason) in [
            (510, "protective MBR"),
            (512, "primary GPT header"),
            (1024, "primary GPT table"),
            (size - 513, "backup GPT table"),
            (size - 512, "backup GPT header"),
        ] {
            expect_verification_failure(
                &image,
                |draft| {
                    draft.seek(SeekFrom::Start(offset))?;
                    draft.write_all(&[0xff])
                },
                reason,
            );
        }
    }

    #[test]
    fn invalid_generated_crcs_and_valid_but_unplanned_geometry_prevent_publication() {
        let plan = Plan::new_image(2 * crate::plan::MIB).unwrap();
        let mut bad_header = ImageMetadata::new(&plan);
        bad_header.backup[16] ^= 1;
        expect_verification_failure(&bad_header, |_| Ok(()), "checksum");
        let mut bad_table = ImageMetadata::new(&plan);
        bad_table.entries[0][56] ^= 1;
        expect_verification_failure(&bad_table, |_| Ok(()), "checksum");

        let mut planned = plan;
        planned
            .stage(crate::Operation::Create {
                start_bytes: crate::plan::MIB,
                size_bytes: 512,
                name: "data".into(),
            })
            .unwrap();
        let mut other = planned.clone();
        other
            .stage(crate::Operation::Resize {
                partition_id: other.disk().partitions[0].id.clone(),
                size_bytes: 1024,
            })
            .unwrap();
        let mut wrong_layout = ImageMetadata::new(&other);
        wrong_layout.plan = &planned;
        expect_verification_failure(&wrong_layout, |_| Ok(()), "layout differs");
    }
}
