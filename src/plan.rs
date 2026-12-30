use crate::{Disk, DiskWizError, Partition, PartitionTable};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub(crate) const MIB: u64 = 1024 * 1024;
pub(crate) const GPT_ENTRIES: usize = 128;
pub(crate) const GPT_ENTRY_SIZE: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Extent {
    pub start_bytes: u64,
    pub size_bytes: u64,
}

impl Extent {
    fn end(self) -> Option<u64> {
        self.start_bytes.checked_add(self.size_bytes)
    }
}

impl From<&Partition> for Extent {
    fn from(partition: &Partition) -> Self {
        Self {
            start_bytes: partition.start_bytes,
            size_bytes: partition.size_bytes,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    Create {
        start_bytes: u64,
        size_bytes: u64,
        name: String,
    },
    Delete {
        partition_id: String,
    },
    /// A separately reviewed request for a protected or mounted partition.
    /// Staging or restoring it never grants permission to run the plan.
    DeleteProtected {
        partition_id: String,
    },
    Resize {
        partition_id: String,
        size_bytes: u64,
    },
}

#[derive(Clone, Debug)]
pub struct Plan {
    original: Disk,
    projected: Disk,
    operations: Vec<Operation>,
    undone: Vec<Operation>,
    target: Target,
    inspected_usable: Option<Extent>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Target {
    Physical,
    Image,
    InspectedImage,
}

impl Plan {
    pub fn new(mut disk: Disk) -> Result<Self, DiskWizError> {
        disk.partitions
            .sort_unstable_by_key(|partition| partition.start_bytes);
        validate_disk(&disk)?;
        Ok(Self {
            original: disk.clone(),
            projected: disk,
            operations: Vec::new(),
            undone: Vec::new(),
            target: Target::Physical,
            inspected_usable: None,
        })
    }

    pub fn new_image(size_bytes: u64) -> Result<Self, DiskWizError> {
        if !(2 * MIB..=i64::MAX as u64).contains(&size_bytes) || !size_bytes.is_multiple_of(512) {
            return Err(DiskWizError::new(
                "An image must be at least 2 MiB, fit a signed 64-bit file length, and align to 512 bytes",
            ));
        }
        let mut plan = Self::new(Disk {
            id: "image".into(),
            name: "New GPT image".into(),
            model: None,
            media_type: None,
            bus: None,
            device_token: None,
            size_bytes,
            logical_sector_size: 512,
            table: PartitionTable::Gpt,
            read_only: false,
            partitions: Vec::new(),
        })?;
        plan.target = Target::Image;
        Ok(plan)
    }

    pub(crate) fn inspected(mut disk: Disk, usable: Option<Extent>) -> Result<Self, DiskWizError> {
        disk.read_only = true;
        let mut plan = Self::new(disk)?;
        plan.target = Target::InspectedImage;
        // The parser validated these exact LBAs against both GPT copies. A
        // read-only snapshot must not apply new-image alignment assumptions.
        plan.inspected_usable = usable;
        Ok(plan)
    }

    pub(crate) fn is_inspected(&self) -> bool {
        self.target == Target::InspectedImage
    }

    pub fn original(&self) -> &Disk {
        &self.original
    }

    /// The initial layout with no pending operations or redo history.
    pub fn original_plan(&self) -> Self {
        Self {
            original: self.original.clone(),
            projected: self.original.clone(),
            operations: Vec::new(),
            undone: Vec::new(),
            target: self.target,
            inspected_usable: self.inspected_usable,
        }
    }

    pub fn disk(&self) -> &Disk {
        &self.projected
    }

    pub fn operations(&self) -> &[Operation] {
        &self.operations
    }

    pub fn is_image(&self) -> bool {
        self.target == Target::Image
    }

    /// The head and tail reservations are deliberately conservative on physical disks.
    /// The exact header boundaries for a new image are defined by DiskWiz.
    pub fn usable_extent(&self) -> Option<Extent> {
        self.inspected_usable
            .or_else(|| usable_extent(&self.projected))
    }

    pub fn free_extents(&self) -> Vec<Extent> {
        let Some(usable) = self.usable_extent() else {
            return Vec::new();
        };
        let end = usable.end().expect("bounded usable extent");
        let mut remaining_start = usable.start_bytes;
        let mut extents = Vec::new();
        for partition in &self.projected.partitions {
            let start = partition.start_bytes.min(end);
            if start > remaining_start {
                extents.push(Extent {
                    start_bytes: remaining_start,
                    size_bytes: start - remaining_start,
                });
            }
            let partition_end = Extent::from(partition)
                .end()
                .expect("validated partition geometry");
            remaining_start = remaining_start.max(partition_end.min(end));
        }
        if remaining_start < end {
            extents.push(Extent {
                start_bytes: remaining_start,
                size_bytes: end - remaining_start,
            });
        }
        extents
    }

    pub fn stage(&mut self, operation: Operation) -> Result<(), DiskWizError> {
        if matches!(operation, Operation::DeleteProtected { .. }) && self.target != Target::Physical
        {
            return Err(DiskWizError::new(
                "Protected deletion is only available for physical drives",
            ));
        }
        apply(&mut self.projected, &operation, self.operations.len())?;
        self.operations.push(operation);
        self.clear_redo();
        Ok(())
    }

    pub fn undo(&mut self) -> bool {
        let Some(operation) = self.operations.pop() else {
            return false;
        };
        self.undone.push(operation);
        self.projected = self.original.clone();
        for (index, operation) in self.operations.iter().enumerate() {
            apply(&mut self.projected, operation, index).expect("operations validated when staged");
        }
        true
    }

    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    /// Undone operations in stack order. The last entry would be redone next.
    pub fn redo_operations(&self) -> &[Operation] {
        &self.undone
    }

    pub fn redo(&mut self) -> bool {
        let Some(operation) = self.undone.pop() else {
            return false;
        };
        apply(&mut self.projected, &operation, self.operations.len())
            .expect("redo follows the same validated operation prefix");
        self.operations.push(operation);
        true
    }

    pub(crate) fn clear_redo(&mut self) {
        self.undone.clear();
    }

    pub fn export_json(&self) -> Result<String, DiskWizError> {
        #[derive(Serialize)]
        struct Export<'a> {
            schema_version: u32,
            target: Target,
            original: &'a Disk,
            projected: &'a Disk,
            operations: &'a [Operation],
            #[serde(skip_serializing_if = "Option::is_none")]
            usable_extent: Option<Extent>,
            free_extents: Vec<Extent>,
        }

        Ok(serde_json::to_string_pretty(&Export {
            schema_version: 1,
            target: self.target,
            original: &self.original,
            projected: &self.projected,
            operations: &self.operations,
            usable_extent: self.inspected_usable,
            free_extents: self.free_extents(),
        })?)
    }
}

// Windows can report an entire volume as a single MBR partition at byte zero.
// It has no separate partition table space available for planning.
pub(crate) fn is_whole_device_volume(disk: &Disk) -> bool {
    disk.table == PartitionTable::Mbr
        && disk.size_bytes > 0
        && matches!(disk.partitions.as_slice(), [part] if part.start_bytes == 0 && part.size_bytes == disk.size_bytes)
}

fn validate_disk(disk: &Disk) -> Result<(), DiskWizError> {
    let sector = u64::from(disk.logical_sector_size);
    if !(512..=65536).contains(&sector)
        || !sector.is_power_of_two()
        || disk.size_bytes == 0
        || !disk.size_bytes.is_multiple_of(sector)
    {
        return Err(DiskWizError::new(
            "Disk size or logical sector size is unavailable or invalid",
        ));
    }
    // Resizes preserve legacy starts before 1 MiB. Check the actual minimum
    // GPT metadata reservations here, before accepting any such partition.
    let (mut previous_end, disk_end) = if disk.table == PartitionTable::Gpt {
        gpt_bounds(disk)
            .ok_or_else(|| DiskWizError::new("Disk is too small for both GPT copies"))?
    } else if disk.read_only && is_whole_device_volume(disk) && disk.partitions[0].protected {
        (0, disk.size_bytes)
    } else {
        (sector, disk.size_bytes)
    };
    let mut ids = HashSet::new();
    for partition in &disk.partitions {
        let end = Extent::from(partition)
            .end()
            .filter(|&end| end <= disk_end)
            .ok_or_else(|| DiskWizError::new("A partition extends beyond the usable disk area"))?;
        if partition.size_bytes == 0
            || partition.start_bytes < previous_end
            || !partition.start_bytes.is_multiple_of(sector)
            || !partition.size_bytes.is_multiple_of(sector)
            || partition.id.is_empty()
            || !ids.insert(&partition.id)
        {
            return Err(DiskWizError::new(
                "Partition geometry is incomplete, overlapping, or unsupported",
            ));
        }
        previous_end = end;
    }
    Ok(())
}

pub(crate) fn gpt_table_sectors(sector: u64) -> u64 {
    ((GPT_ENTRIES * GPT_ENTRY_SIZE) as u64).div_ceil(sector)
}

fn gpt_bounds(disk: &Disk) -> Option<(u64, u64)> {
    let sector = u64::from(disk.logical_sector_size);
    let copy_bytes = (gpt_table_sectors(sector) + 1) * sector;
    let start = sector + copy_bytes; // protective MBR, header, and entries
    let end = disk.size_bytes.checked_sub(copy_bytes)?;
    (start < end).then_some((start, end))
}

fn usable_extent(disk: &Disk) -> Option<Extent> {
    let sector = u64::from(disk.logical_sector_size);
    let end = match disk.table {
        PartitionTable::Gpt => gpt_bounds(disk)?.1,
        PartitionTable::Mbr if is_whole_device_volume(disk) => return None,
        PartitionTable::Mbr => disk.size_bytes.min((u64::from(u32::MAX) + 1) * sector),
        PartitionTable::Unknown => return None,
    };
    (end > MIB).then_some(Extent {
        start_bytes: MIB,
        size_bytes: end.saturating_sub(MIB),
    })
}

fn apply(disk: &mut Disk, operation: &Operation, index: usize) -> Result<(), DiskWizError> {
    if disk.read_only {
        return Err(DiskWizError::new(
            "Planning changes on this disk is disabled",
        ));
    }
    let usable = usable_extent(disk)
        .ok_or_else(|| DiskWizError::new("The disk has no supported editable partition table"))?;

    match operation {
        Operation::Create {
            start_bytes,
            size_bytes,
            name,
        } => {
            let max_count = if disk.table == PartitionTable::Mbr {
                4
            } else {
                GPT_ENTRIES
            };
            if disk.partitions.len() >= max_count {
                return Err(DiskWizError::new("The partition table is full"));
            }
            if name.encode_utf16().count() > 36 || name.chars().any(char::is_control) {
                return Err(DiskWizError::new(
                    "Partition names must fit 36 UTF-16 code units and contain no control characters",
                ));
            }
            validate_edit(disk, usable, *start_bytes, *size_bytes, None)?;
            // The namespace is separate from native operating system partition IDs.
            let mut id = format!("planned-{}", index + 1);
            while disk.partitions.iter().any(|partition| partition.id == id) {
                id.push('-');
            }
            disk.partitions.push(Partition {
                id,
                partition_token: None,
                write_blocked: false,
                name: name.clone(),
                start_bytes: *start_bytes,
                size_bytes: *size_bytes,
                filesystem: None,
                mount_points: Vec::new(),
                protected: false,
                protection_reason: None,
            });
            disk.partitions
                .sort_unstable_by_key(|partition| partition.start_bytes);
        }
        Operation::Delete { partition_id } => {
            let index = editable_partition(disk, partition_id)?;
            disk.partitions.remove(index);
        }
        Operation::DeleteProtected { partition_id } => {
            let index = partition_index(disk, partition_id)?;
            let partition = &disk.partitions[index];
            if !partition.protected && partition.mount_points.is_empty() {
                return Err(DiskWizError::new(
                    "This partition is neither protected nor mounted. Review the deletion again",
                ));
            }
            disk.partitions.remove(index);
        }
        Operation::Resize {
            partition_id,
            size_bytes,
        } => {
            let idx = editable_partition(disk, partition_id)?;
            let start = disk.partitions[idx].start_bytes;
            validate_edit(disk, usable, start, *size_bytes, Some(idx))?;
            disk.partitions[idx].size_bytes = *size_bytes;
        }
    }
    Ok(())
}

fn partition_index(disk: &Disk, id: &str) -> Result<usize, DiskWizError> {
    let index = disk
        .partitions
        .iter()
        .position(|partition| partition.id == id)
        .ok_or_else(|| DiskWizError::new(format!("Partition {id} is missing")))?;
    if disk.partitions[index].write_blocked {
        return Err(DiskWizError::new(
            "Windows is using or write-protecting this partition.",
        ));
    }
    Ok(index)
}

fn editable_partition(disk: &Disk, id: &str) -> Result<usize, DiskWizError> {
    let index = partition_index(disk, id)?;
    let partition = &disk.partitions[index];
    if partition.protected || !partition.mount_points.is_empty() {
        return Err(DiskWizError::new(format!(
            "Partition {id} is protected or mounted"
        )));
    }
    Ok(index)
}

fn validate_edit(
    disk: &Disk,
    usable: Extent,
    start: u64,
    size: u64,
    ignored: Option<usize>,
) -> Result<(), DiskWizError> {
    let sector = u64::from(disk.logical_sector_size);
    if size == 0 || !start.is_multiple_of(sector) || !size.is_multiple_of(sector) {
        return Err(DiskWizError::new(format!(
            "Start and positive size must align to {sector}-byte sectors"
        )));
    }
    if disk.table == PartitionTable::Mbr && size / sector > u64::from(u32::MAX) {
        return Err(DiskWizError::new(
            "The proposed partition exceeds the MBR size field",
        ));
    }
    let end = start
        .checked_add(size)
        .filter(|&end| {
            // A resize keeps its start, which older disks place before the first MiB.
            (ignored.is_some() || start >= usable.start_bytes)
                && end <= usable.end().expect("validated usable extent")
        })
        .ok_or_else(|| {
            DiskWizError::new(
                "The proposed range intersects reserved space or extends beyond the disk",
            )
        })?;
    for (index, partition) in disk.partitions.iter().enumerate() {
        if Some(index) == ignored {
            continue;
        }
        let occupied = Extent::from(partition);
        if start < occupied.end().expect("validated partition geometry")
            && end > occupied.start_bytes
        {
            return Err(DiskWizError::new(format!(
                "The proposed range overlaps partition {}",
                partition.id
            )));
        }
    }
    Ok(())
}
