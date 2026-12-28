use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use crate::{
    Disk, Inventory, Operation, Partition, PartitionTable, Plan, create_image, inventory,
    write_plan,
};

pub(crate) const MIB: u64 = 1 << 20;
pub(crate) const DEFAULT_IMAGE_MIB: u64 = 512;

pub(crate) fn output_extension(mut path: PathBuf, extension: &str) -> PathBuf {
    // Keep directory syntax intact for the output validator. set_extension
    // would silently turn "backups/" or "backups/." into "backups.img".
    if path.extension().is_none()
        && let Some(name) = path.file_name()
        && path
            .as_os_str()
            .as_encoded_bytes()
            .ends_with(name.as_encoded_bytes())
    {
        path.as_mut_os_string().push(".");
        path.as_mut_os_string().push(extension);
    }
    path
}

pub(crate) enum JobResult {
    Inventory(Result<Inventory, String>),
    Image(Result<PathBuf, String>),
}

pub(crate) struct Job {
    pub(crate) label: &'static str,
    pub(crate) receiver: Receiver<JobResult>,
    pub(crate) is_write: bool,
}

pub(crate) struct Drive {
    pub(crate) key: String,
    base: Option<Disk>,
    pub(crate) plan: Plan,
    pub(crate) selected: Option<Selection>,
    changed: Option<Disk>,
    pub(crate) disconnected: bool,
}

impl Drive {
    fn new(key: String, base: Option<Disk>, plan: Plan) -> Self {
        let selected = plan
            .disk()
            .partitions
            .first()
            .map(|partition| Selection::Partition(partition.id.clone()))
            .or_else(|| {
                plan.free_extents()
                    .first()
                    .map(|extent| Selection::Free(extent.start_bytes))
            });
        Self {
            key,
            base,
            plan,
            selected,
            changed: None,
            disconnected: false,
        }
    }

    fn physical(disk: Disk) -> Result<Self, String> {
        let plan = Plan::new(disk.clone()).map_err(|error| error.to_string())?;
        Ok(Self::new(disk.id.clone(), Some(disk), plan))
    }

    pub(crate) fn stale(&self) -> bool {
        self.disconnected || self.changed.is_some()
    }

    pub(crate) fn label(&self) -> String {
        if self.plan.is_image() {
            format!("Image {}", self.key.trim_start_matches("image:"))
        } else {
            self.plan.disk().name.clone()
        }
    }

    pub(crate) fn selected_region<'r, 'p>(
        &self,
        regions: &'r [Region<'p>],
    ) -> Option<&'r Region<'p>> {
        self.selected
            .as_ref()
            .and_then(|selected| regions.iter().find(|region| &region.selection == selected))
    }
}

pub(crate) struct Notice {
    pub(crate) message: String,
    pub(crate) error: bool,
}

#[derive(Default)]
pub(crate) struct Workspace {
    pub(crate) drives: Vec<Drive>,
    pub(crate) current: Option<String>,
    images: usize,
    pub(crate) warnings: Vec<String>,
    pub(crate) notice: Option<Notice>,
    pub(crate) job: Option<Job>,
}

impl Workspace {
    pub(crate) fn current(&self) -> Option<&Drive> {
        self.drives
            .iter()
            .find(|drive| Some(&drive.key) == self.current.as_ref())
    }

    pub(crate) fn current_mut(&mut self) -> Option<&mut Drive> {
        self.drives
            .iter_mut()
            .find(|drive| Some(&drive.key) == self.current.as_ref())
    }

    pub(crate) fn notify(&mut self, message: impl Into<String>, error: bool) {
        self.notice = Some(Notice {
            message: message.into(),
            error,
        });
    }

    fn start_job(
        &mut self,
        wake: impl FnOnce() + Send + 'static,
        label: &'static str,
        is_write: bool,
        run: impl FnOnce() -> JobResult + Send + 'static,
    ) {
        let (sender, receiver) = mpsc::channel();
        match std::thread::Builder::new()
            .name("diskwiz-worker".into())
            .spawn(move || {
                let _ = sender.send(run());
                wake();
            }) {
            Ok(_) => {
                self.job = Some(Job {
                    label,
                    receiver,
                    is_write,
                })
            }
            Err(error) => self.notify(format!("Could not start {label}: {error}"), true),
        }
    }

    pub(crate) fn refresh(&mut self, wake: impl FnOnce() + Send + 'static) {
        if self.job.is_none() {
            self.notice = None;
            self.start_job(wake, "Reading drive inventory", false, || {
                JobResult::Inventory(inventory().map_err(|error| error.to_string()))
            });
        }
    }

    pub(crate) fn poll_job(&mut self) {
        let Some(job) = &self.job else { return };
        let result = match job.receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.job = None;
                self.notify("The drive task ended unexpectedly.", true);
                return;
            }
        };
        self.job = None;
        match result {
            JobResult::Inventory(Ok(inventory)) => self.replace_inventory(inventory),
            JobResult::Image(Ok(path)) => {
                self.notify(format!("Image written to {}", path.display()), false)
            }
            JobResult::Inventory(Err(error)) | JobResult::Image(Err(error)) => {
                self.notify(error, true)
            }
        }
    }

    pub(crate) fn replace_inventory(&mut self, inventory: Inventory) {
        self.warnings = inventory.warnings;
        let mut previous = std::mem::take(&mut self.drives);
        for mut disk in inventory.disks {
            disk.partitions
                .sort_unstable_by_key(|partition| partition.start_bytes);
            let old = previous
                .iter()
                .position(|drive| drive.base.as_ref().is_some_and(|base| base.id == disk.id));
            if let Some(old) = old {
                let mut drive = previous.remove(old);
                if drive.base.as_ref() == Some(&disk) {
                    drive.changed = None;
                    drive.disconnected = false;
                    self.drives.push(drive);
                    continue;
                }
                if !drive.plan.operations().is_empty() {
                    drive.changed = Some(disk);
                    drive.disconnected = false;
                    self.drives.push(drive);
                    continue;
                }
            }
            let id = disk.id.clone();
            match Drive::physical(disk) {
                Ok(drive) => self.drives.push(drive),
                Err(error) => self.warnings.push(format!("{id}: {error}")),
            }
        }
        self.drives
            .extend(previous.into_iter().filter_map(|mut drive| {
                if drive.plan.is_image() {
                    Some(drive)
                } else if !drive.plan.operations().is_empty() {
                    drive.changed = None;
                    drive.disconnected = true;
                    Some(drive)
                } else {
                    None
                }
            }));
        if self.current().is_none() {
            self.current = self.drives.first().map(|drive| drive.key.clone());
        }
    }

    pub(crate) fn new_image(&mut self, size_bytes: u64) -> Result<(), String> {
        let plan = Plan::new_image(size_bytes).map_err(|error| error.to_string())?;
        self.images += 1;
        let key = format!("image:{}", self.images);
        self.current = Some(key.clone());
        self.drives.push(Drive::new(key, None, plan));
        self.notify(
            "Image draft ready. Select unallocated space to add a partition.",
            false,
        );
        Ok(())
    }

    pub(crate) fn stage(&mut self, operation: Operation) -> Result<(), String> {
        let drive = self.current_mut().ok_or("Choose a drive first.")?;
        if drive.stale() {
            return Err(
                "The drive layout changed. Undo the queued operations to load the latest layout."
                    .into(),
            );
        }
        let start = match &operation {
            Operation::Create { start_bytes, .. } => Some(*start_bytes),
            _ => None,
        };
        drive
            .plan
            .stage(operation)
            .map_err(|error| error.to_string())?;
        if let Some(start) = start {
            drive.selected = drive
                .plan
                .disk()
                .partitions
                .iter()
                .find(|partition| partition.start_bytes == start)
                .map(|partition| Selection::Partition(partition.id.clone()));
        }
        let layout = regions(&drive.plan);
        if drive.selected_region(&layout).is_none() {
            drive.selected = layout
                .iter()
                .find(|region| matches!(region.selection, Selection::Free(_)))
                .map(|region| region.selection.clone());
        }
        // A prior export, image write or creation hint describes the old layout.
        self.notice = None;
        Ok(())
    }

    pub(crate) fn undo(&mut self) {
        let Some(drive) = self
            .drives
            .iter_mut()
            .find(|drive| Some(&drive.key) == self.current.as_ref())
        else {
            return;
        };
        if !drive.plan.undo() {
            return;
        }
        self.notice = None;
        if drive.plan.operations().is_empty() {
            if let Some(new_disk) = drive.changed.take() {
                let key = drive.key.clone();
                match Drive::physical(new_disk) {
                    Ok(replacement) => *drive = replacement,
                    Err(error) => {
                        self.drives.retain(|drive| drive.key != key);
                        self.current = self.drives.first().map(|drive| drive.key.clone());
                        self.warnings.push(format!("{key}: {error}"));
                        self.notify(error, true);
                    }
                }
                return;
            }
            if drive.disconnected {
                let key = drive.key.clone();
                self.drives.retain(|drive| drive.key != key);
                self.current = self.drives.first().map(|drive| drive.key.clone());
                return;
            }
        }
        let layout = regions(&drive.plan);
        if drive.selected_region(&layout).is_none() {
            drive.selected = layout
                .iter()
                .find(|region| !matches!(region.selection, Selection::Reserved(_)))
                .map(|region| region.selection.clone());
        }
    }

    pub(crate) fn export(&mut self, path: &Path) -> Result<(), String> {
        let drive = self.current().ok_or("Choose a drive first.")?;
        if drive.stale() {
            return Err("Undo queued changes on the stale drive before exporting.".into());
        }
        write_plan(path, &drive.plan).map_err(|error| error.to_string())?;
        self.notify(format!("Plan exported to {}", path.display()), false);
        Ok(())
    }

    pub(crate) fn write_image(&mut self, path: PathBuf, wake: impl FnOnce() + Send + 'static) {
        self.start_image_write(path, wake, create_image);
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn write_reviewed_image(
        &mut self,
        path: PathBuf,
        resolved: PathBuf,
        wake: impl FnOnce() + Send + 'static,
    ) {
        self.start_image_write(path, wake, move |path, plan| {
            crate::image::create_reviewed_image(path, plan, &resolved)
        });
    }

    fn start_image_write(
        &mut self,
        path: PathBuf,
        wake: impl FnOnce() + Send + 'static,
        write: impl FnOnce(&Path, &Plan) -> Result<(), crate::DiskWizError> + Send + 'static,
    ) {
        if self.job.is_none()
            && let Some(drive) = self.current().filter(|drive| drive.plan.is_image())
        {
            let plan = drive.plan.clone();
            self.notice = None;
            self.start_job(wake, "Writing disk image", true, move || {
                let result = write(&path, &plan)
                    .map(|()| path)
                    .map_err(|error| error.to_string());
                JobResult::Image(result)
            });
        }
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        if let Some(job) = self.job.take().filter(|job| job.is_write) {
            // A frontend can lose its display while a file is being written.
            // The writer owns cleanup and must finish before the process exits.
            let _ = job.receiver.recv();
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Selection {
    Partition(String),
    Free(u64),
    Reserved(u64),
}

pub(crate) struct Region<'a> {
    pub(crate) selection: Selection,
    pub(crate) start: u64,
    pub(crate) size: u64,
    pub(crate) partition: Option<&'a Partition>,
    mapped: bool,
}

pub(crate) fn regions(plan: &Plan) -> Vec<Region<'_>> {
    let disk = plan.disk();
    let mut visible: Vec<_> = disk
        .partitions
        .iter()
        .map(|partition| Region {
            selection: Selection::Partition(partition.id.clone()),
            start: partition.start_bytes,
            size: partition.size_bytes,
            partition: Some(partition),
            mapped: true,
        })
        .chain(plan.free_extents().into_iter().map(|extent| Region {
            selection: Selection::Free(extent.start_bytes),
            start: extent.start_bytes,
            size: extent.size_bytes,
            partition: None,
            mapped: true,
        }))
        .collect();
    visible.sort_by_key(|region| region.start);
    let mut covered = Vec::new();
    let mut cursor = 0;
    let mapped = plan.usable_extent().is_some();
    for region in visible {
        if cursor < region.start {
            covered.push(reserved(cursor, region.start, mapped));
        }
        cursor = cursor.max(region.start.saturating_add(region.size));
        covered.push(region);
    }
    if cursor < disk.size_bytes {
        covered.push(reserved(cursor, disk.size_bytes, mapped));
    }
    covered
}

fn reserved(start: u64, end: u64, mapped: bool) -> Region<'static> {
    Region {
        selection: Selection::Reserved(start),
        start,
        size: end - start,
        partition: None,
        mapped,
    }
}

impl Region<'_> {
    pub(crate) fn label(&self) -> &str {
        match (&self.selection, self.partition) {
            (Selection::Free(_), _) => "Unallocated",
            (Selection::Reserved(_), _) if self.mapped => "Reserved",
            (Selection::Reserved(_), _) => "Unmapped",
            (_, Some(partition)) if !partition.name.trim().is_empty() => &partition.name,
            (_, Some(partition)) => &partition.id,
            _ => "Partition",
        }
    }
}

pub(crate) fn bytes(size: u64) -> String {
    for (unit, threshold) in [
        ("TiB", 1u64 << 40),
        ("GiB", 1 << 30),
        ("MiB", 1 << 20),
        ("KiB", 1 << 10),
    ] {
        if size >= threshold {
            return format!("{:.1} {unit}", size as f64 / threshold as f64);
        }
    }
    format!("{size} B")
}

pub(crate) fn display_name(partition: &Partition) -> &str {
    if partition.name.trim().is_empty() {
        &partition.id
    } else {
        &partition.name
    }
}

pub(crate) fn operation_label(drive: &Drive, operation: &Operation) -> String {
    match operation {
        Operation::Create {
            name,
            start_bytes,
            size_bytes,
        } => format!(
            "Create {name} · {} at {}",
            bytes(*size_bytes),
            bytes(*start_bytes)
        ),
        Operation::Delete { partition_id } => {
            format!("Delete {}", operation_partition(drive, partition_id))
        }
        Operation::Resize {
            partition_id,
            size_bytes,
        } => format!(
            "Resize {} to {}",
            operation_partition(drive, partition_id),
            bytes(*size_bytes)
        ),
    }
}

fn operation_partition<'a>(drive: &'a Drive, id: &'a str) -> &'a str {
    drive
        .plan
        .disk()
        .partitions
        .iter()
        .chain(drive.base.iter().flat_map(|disk| &disk.partitions))
        .find(|partition| partition.id == id)
        .map(display_name)
        .unwrap_or(id)
}

impl Drive {
    pub(crate) fn editable(&self) -> bool {
        let disk = self.plan.disk();
        !self.stale() && !disk.read_only && disk.table != PartitionTable::Unknown
    }
}

impl Region<'_> {
    pub(crate) fn editable_partition(&self) -> Option<&Partition> {
        self.partition
            .filter(|partition| !partition.protected && partition.mount_points.is_empty())
    }
}

pub(crate) fn max_partition_size(partition: &Partition, regions: &[Region<'_>]) -> u64 {
    let end = partition.start_bytes.saturating_add(partition.size_bytes);
    let extra = regions
        .iter()
        .find(|region| region.selection == Selection::Free(end))
        .map_or(0, |region| region.size);
    partition.size_bytes.saturating_add(extra)
}

pub(crate) fn default_partition_size(extent: u64) -> u64 {
    let aligned = (extent / MIB) * MIB;
    if aligned > 0 { aligned } else { extent }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_extensions_do_not_convert_directory_paths_to_files() {
        for path in ["backups/", "backups/.", "dir/../", ".", ""] {
            assert_eq!(output_extension(path.into(), "img").as_os_str(), path);
        }
        assert_eq!(
            output_extension("draft".into(), "img"),
            Path::new("draft.img")
        );
        assert_eq!(
            output_extension("plan.JSON".into(), "json"),
            Path::new("plan.JSON")
        );
    }

    #[test]
    fn notices_follow_the_layout_they_describe() {
        let mut workspace = Workspace::default();
        workspace.new_image(16 * MIB).unwrap();
        assert!(workspace.notice.is_some());
        workspace
            .stage(Operation::Create {
                start_bytes: MIB,
                size_bytes: MIB,
                name: "Data".into(),
            })
            .unwrap();
        assert!(workspace.notice.is_none());
        workspace.notify("Plan exported", false);
        workspace.undo();
        assert!(workspace.notice.is_none());
    }
}
