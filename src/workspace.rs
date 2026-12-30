use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use crate::{Disk, Inventory, Operation, Partition, PartitionTable, Plan, inventory, write_plan};

#[cfg(feature = "desktop")]
mod recovery;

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
    Inspected(Result<Box<Plan>, String>),
}

pub(crate) struct Job {
    pub(crate) label: &'static str,
    pub(crate) receiver: Receiver<JobResult>,
    pub(crate) is_write: bool,
    inventory: bool,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Task {
    Inventory,
    Inspection,
    Write,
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

    pub(crate) fn is_inspected(&self) -> bool {
        self.plan.is_inspected()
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
    #[cfg(feature = "desktop")]
    recovery: recovery::Recovery,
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
        task: Task,
        run: impl FnOnce() -> JobResult + Send + 'static,
    ) {
        let (sender, receiver) = mpsc::channel();
        let label = match task {
            Task::Inventory => "Reading drive inventory",
            Task::Inspection => "Inspecting image",
            Task::Write => "Writing disk image",
        };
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
                    is_write: task == Task::Write,
                    inventory: task == Task::Inventory,
                })
            }
            Err(error) => {
                if task == Task::Inventory {
                    self.replace_inventory(Inventory::default());
                }
                self.notify(format!("Could not start {label}: {error}"), true);
            }
        }
    }

    pub(crate) fn refresh(&mut self, wake: impl FnOnce() + Send + 'static) {
        if self.job.is_none() {
            self.notice = None;
            self.start_job(wake, Task::Inventory, || {
                JobResult::Inventory(inventory().map_err(|error| error.to_string()))
            });
        }
    }

    pub(crate) fn open_image(&mut self, path: PathBuf, wake: impl FnOnce() + Send + 'static) {
        if self.job.is_none() {
            self.notice = None;
            self.start_job(wake, Task::Inspection, move || {
                JobResult::Inspected(
                    crate::inspect::inspect_layout(&path)
                        .and_then(|(disk, usable)| Plan::inspected(disk, usable))
                        .map(Box::new)
                        .map_err(|error| error.to_string()),
                )
            });
        }
    }

    pub(crate) fn poll_job(&mut self) {
        let Some(job) = &self.job else { return };
        let result = match job.receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                if job.inventory {
                    self.replace_inventory(Inventory::default());
                }
                self.job = None;
                self.notify("The drive task ended unexpectedly.", true);
                return;
            }
        };
        self.job = None;
        match result {
            JobResult::Inventory(Ok(inventory)) => self.replace_inventory(inventory),
            JobResult::Inspected(Ok(plan)) => {
                let key = format!("inspected:{}", uuid::Uuid::new_v4());
                self.current = Some(key.clone());
                self.drives.push(Drive::new(key, None, *plan));
                self.notify("Opened a read-only snapshot of the image.", false);
            }
            JobResult::Inspected(Err(error)) | JobResult::Image(Err(error)) => {
                self.notify(error, true)
            }
            JobResult::Image(Ok(path)) => self.notify(
                format!("Image written and verified at {}", path.display()),
                false,
            ),
            JobResult::Inventory(Err(error)) => {
                self.replace_inventory(Inventory::default());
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
                    drive.plan.clear_redo();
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
                if drive.base.is_none() {
                    Some(drive)
                } else if !drive.plan.operations().is_empty() {
                    drive.plan.clear_redo();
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
        #[cfg(feature = "desktop")]
        self.check_growth(&plan, None)?;
        self.images += 1;
        let key = format!("image:{}", self.images);
        self.current = Some(key.clone());
        self.drives.push(Drive::new(key, None, plan));
        #[cfg(feature = "desktop")]
        self.autosave();
        self.notify(
            "Image draft ready. Select unallocated space to add a partition.",
            false,
        );
        Ok(())
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn close_image(&mut self, key: &str) -> Result<(), String> {
        if self.job.is_some() {
            return Err("Wait for the drive task to finish.".into());
        }
        let index = self
            .drives
            .iter()
            .position(|drive| drive.key == key)
            .filter(|_| self.current.as_deref() == Some(key))
            .ok_or("The selected image changed. Review it again.")?;
        let drive = &self.drives[index];
        if drive.plan.is_image() {
            // Commit the new snapshot first. On error the draft and selection
            // must remain intact so the user can retry or export the plan.
            self.save_drafts(Some(key))?;
        } else if !drive.is_inspected() {
            return Err("Only image drafts and inspected images can be closed.".into());
        }
        self.drives.remove(index);
        self.current = self
            .drives
            .get(index)
            .or_else(|| self.drives.last())
            .map(|drive| drive.key.clone());
        self.notice = None;
        Ok(())
    }

    pub(crate) fn stage(&mut self, operation: Operation) -> Result<(), String> {
        let drive = self.current().ok_or("Choose a drive first.")?;
        if drive.stale() {
            return Err(
                "The drive layout changed. Undo the queued operations to load the latest layout."
                    .into(),
            );
        }
        #[cfg(feature = "desktop")]
        self.check_growth(&drive.plan, Some(&operation))?;
        let drive = self.current_mut().expect("selected drive");
        drive
            .plan
            .stage(operation)
            .map_err(|error| error.to_string())?;
        Self::after_edit(drive);
        self.notice = None;
        #[cfg(feature = "desktop")]
        self.autosave();
        Ok(())
    }

    fn after_edit(drive: &mut Drive) {
        if let Some(Operation::Create { start_bytes, .. }) = drive.plan.operations().last() {
            drive.selected = drive
                .plan
                .disk()
                .partitions
                .iter()
                .find(|partition| partition.start_bytes == *start_bytes)
                .map(|partition| Selection::Partition(partition.id.clone()));
        }
        let layout = regions(&drive.plan);
        if drive.selected_region(&layout).is_none() {
            drive.selected = layout
                .iter()
                .find(|region| matches!(region.selection, Selection::Free(_)))
                .map(|region| region.selection.clone());
        }
    }

    pub(crate) fn redo(&mut self) {
        #[cfg(feature = "desktop")]
        if let Some(drive) = self.current().filter(|drive| drive.editable())
            && let Some(operation) = drive.plan.redo_operations().last()
            && let Err(error) = self.check_growth(&drive.plan, Some(operation))
        {
            self.notify(error, true);
            return;
        }
        let Some(drive) = self.current_mut() else {
            return;
        };
        if !drive.editable() || !drive.plan.redo() {
            return;
        }
        Self::after_edit(drive);
        self.notice = None;
        #[cfg(feature = "desktop")]
        self.autosave();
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
        if drive.stale() {
            drive.plan.clear_redo();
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
                #[cfg(feature = "desktop")]
                self.autosave();
                return;
            }
            if drive.disconnected {
                let key = drive.key.clone();
                self.drives.retain(|drive| drive.key != key);
                self.current = self.drives.first().map(|drive| drive.key.clone());
                #[cfg(feature = "desktop")]
                self.autosave();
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
        #[cfg(feature = "desktop")]
        self.autosave();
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

    #[cfg(all(test, feature = "desktop"))]
    pub(crate) fn write_image(&mut self, path: PathBuf, wake: impl FnOnce() + Send + 'static) {
        self.start_image_write(path, wake, crate::create_image);
    }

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
            self.start_job(wake, Task::Write, move || {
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
    fallback_label: Option<String>,
    mapped: bool,
}

pub(crate) fn regions(plan: &Plan) -> Vec<Region<'_>> {
    let disk = plan.disk();
    let mut visible: Vec<_> = disk
        .partitions
        .iter()
        .enumerate()
        .map(|(index, partition)| Region {
            selection: Selection::Partition(partition.id.clone()),
            start: partition.start_bytes,
            size: partition.size_bytes,
            partition: Some(partition),
            fallback_label: (plan.is_inspected() && partition.name.trim().is_empty())
                .then(|| format!("Partition {}", index + 1)),
            mapped: true,
        })
        .chain(plan.free_extents().into_iter().map(|extent| Region {
            selection: Selection::Free(extent.start_bytes),
            start: extent.start_bytes,
            size: extent.size_bytes,
            partition: None,
            fallback_label: None,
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
        fallback_label: None,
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
            (_, Some(partition)) => self
                .fallback_label
                .as_deref()
                .unwrap_or_else(|| display_name(partition)),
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
            let value = size as f64 / threshold as f64;
            // A small boot partition can otherwise make free space look
            // identical to the whole drive, e.g. 59.96 GiB of 60 GiB.
            if threshold >= 1 << 30
                && value < 100.0
                && !((value * 100.0).round() as u64).is_multiple_of(10)
            {
                return format!("{value:.2} {unit}");
            }
            return format!("{value:.1} {unit}");
        }
    }
    format!("{size} B")
}

pub(crate) fn display_name(partition: &Partition) -> &str {
    if partition.name.trim().is_empty() && partition.id.starts_with("planned-") {
        return "New partition";
    }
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
        Operation::DeleteProtected { partition_id } => {
            format!(
                "Delete protected partition · {}",
                operation_partition(drive, partition_id)
            )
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
        !self.is_inspected()
            && !self.stale()
            && !disk.read_only
            && disk.table != PartitionTable::Unknown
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
    #[test]
    fn small_boot_volume_is_visible_in_remaining_capacity() {
        assert_eq!(super::bytes(60 << 30), "60.0 GiB");
        assert_eq!(super::bytes((60 << 30) - 42_991_616), "59.96 GiB");
    }

    use super::*;

    fn create(start: u64) -> Operation {
        Operation::Create {
            start_bytes: start,
            size_bytes: MIB,
            name: "Data".into(),
        }
    }

    #[test]
    fn redo_replays_history_and_only_successful_edits_branch_it() {
        let mut workspace = Workspace::default();
        workspace.new_image(16 * MIB).unwrap();
        workspace.stage(create(MIB)).unwrap();
        let resize = Operation::Resize {
            partition_id: "planned-1".into(),
            size_bytes: 2 * MIB,
        };
        workspace.stage(resize.clone()).unwrap();
        let before = workspace.current().unwrap().plan.disk().clone();
        workspace.undo();
        workspace.undo();
        let plan = &workspace.current().unwrap().plan;
        assert_eq!(plan.redo_operations(), &[resize, create(MIB)]);
        assert_eq!(plan.disk(), plan.original());
        assert!(!plan.original_plan().can_redo());
        assert!(plan.original_plan().is_image());
        workspace.redo();
        assert_eq!(
            workspace.current().unwrap().selected,
            Some(Selection::Partition("planned-1".into()))
        );
        assert!(workspace.stage(create(MIB)).is_err());
        workspace.redo();
        assert_eq!(workspace.current().unwrap().plan.disk(), &before);
        workspace.undo();
        workspace.stage(create(3 * MIB)).unwrap();
        assert!(!workspace.current().unwrap().plan.can_redo());
    }

    #[test]
    fn changed_and_disconnected_drives_invalidate_redo() {
        for disconnect in [true, false] {
            let mut workspace = Workspace::default();
            let mut disk = Plan::new_image(16 * MIB).unwrap().disk().clone();
            let inventory = |disk| Inventory {
                disks: vec![disk],
                warnings: vec![],
            };
            workspace.replace_inventory(inventory(disk.clone()));
            for start in [MIB, 2 * MIB, 3 * MIB] {
                workspace.stage(create(start)).unwrap();
            }
            workspace.undo();
            workspace.replace_inventory(inventory(disk.clone()));
            assert!(workspace.current().unwrap().plan.can_redo());
            disk.size_bytes += MIB;
            workspace.replace_inventory(if disconnect {
                Inventory::default()
            } else {
                inventory(disk.clone())
            });
            assert!(!workspace.current().unwrap().plan.can_redo());
            workspace.undo();
            workspace.redo();
            assert_eq!(workspace.current().unwrap().plan.operations().len(), 1);
            assert!(!workspace.current().unwrap().plan.can_redo());
            workspace.undo();
            if disconnect {
                assert!(workspace.current().is_none());
            } else {
                assert_eq!(workspace.current().unwrap().plan.original(), &disk);
            }
        }
    }

    #[test]
    fn failed_refresh_and_worker_loss_disconnect_only_physical_plans() {
        for lose_worker in [true, false] {
            let mut workspace = Workspace::default();
            let mut disk = Plan::new_image(8 * MIB).unwrap().original().clone();
            disk.id = "physical".into();
            workspace.replace_inventory(Inventory {
                disks: vec![disk.clone()],
                warnings: vec![],
            });
            workspace.stage(create(MIB)).unwrap();
            workspace.stage(create(2 * MIB)).unwrap();
            workspace.undo();
            workspace.new_image(16 * MIB).unwrap();
            workspace.drives.push(Drive::new(
                "inspection".into(),
                None,
                Plan::inspected(disk, None).unwrap(),
            ));
            workspace.current = Some("physical".into());
            let (sender, receiver) = mpsc::channel();
            workspace.job = Some(Job {
                label: "fixture",
                receiver,
                is_write: false,
                task: Task::Inventory,
            });
            if !lose_worker {
                sender
                    .send(JobResult::Inventory(Err("refresh failed".into())))
                    .unwrap();
            }
            drop(sender);
            workspace.poll_job();
            assert!(workspace.notice.as_ref().unwrap().error);
            let drive = workspace.current().unwrap();
            assert!(drive.disconnected && !drive.editable());
            assert!(!drive.plan.can_redo());
            assert_eq!(drive.plan.operations(), &[create(MIB)]);
            assert!(workspace.stage(create(2 * MIB)).is_err());
            let folder = tempfile::tempdir().unwrap();
            assert!(
                workspace
                    .export(&folder.path().join("refused.json"))
                    .is_err()
            );
            assert!(workspace.drives[1].plan.is_image() && workspace.drives[1].editable());
            assert!(workspace.drives[2].is_inspected() && !workspace.drives[2].stale());
        }
    }

    #[test]
    fn inspected_gpt_uses_its_declared_bounds_and_keeps_fallback_labels_out_of_exports() {
        let mut plan = Plan::new_image(8 * MIB).unwrap();
        plan.stage(create(MIB)).unwrap();
        let mut disk = plan.disk().clone();
        disk.partitions[0].name.clear();
        let id = uuid::Uuid::new_v4().to_string();
        disk.partitions[0].id = id.clone();
        let usable = crate::Extent {
            start_bytes: 34 * 512,
            size_bytes: 6 * MIB - 34 * 512,
        };
        let inspected = Plan::inspected(disk, Some(usable)).unwrap();
        for snapshot in [&inspected, &inspected.original_plan()] {
            assert_eq!(snapshot.usable_extent(), Some(usable));
            let layout = regions(snapshot);
            assert_eq!(layout[0].size, 34 * 512);
            assert_eq!(layout[1].size, MIB - 34 * 512);
            assert_eq!(layout[2].label(), "Partition 1");
            assert_eq!(layout[2].partition.unwrap().id, id);
            assert_eq!(layout[3].size, 4 * MIB);
            assert_eq!(layout[4].label(), "Reserved");
            assert_eq!(layout[4].size, 2 * MIB);
            let export: serde_json::Value =
                serde_json::from_str(&snapshot.export_json().unwrap()).unwrap();
            assert_eq!(export["usable_extent"]["start_bytes"], 34 * 512);
            assert_eq!(export["free_extents"][1]["size_bytes"], 4 * MIB);
            assert_eq!(export["projected"]["partitions"][0]["name"], "");
            assert_eq!(export["original"]["partitions"][0]["id"], id);
        }
    }

    #[test]
    fn inspected_images_survive_refresh_without_becoming_physical_or_writable() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("source.img");
        let mut plan = Plan::new_image(8 * MIB).unwrap();
        plan.stage(create(MIB)).unwrap();
        crate::create_image(&path, &plan).unwrap();
        let mut workspace = Workspace::default();
        let (sender, receiver) = mpsc::channel();
        workspace.open_image(path, move || sender.send(()).unwrap());
        receiver
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap();
        workspace.poll_job();
        workspace.replace_inventory(Inventory::default());
        let drive = workspace.current().unwrap();
        assert!(drive.is_inspected() && !drive.editable() && !drive.plan.is_image());
        assert!(drive.plan.disk().read_only);
        let json: serde_json::Value =
            serde_json::from_str(&drive.plan.export_json().unwrap()).unwrap();
        assert_eq!(json["target"], "inspected_image");
        assert_eq!(json["usable_extent"]["start_bytes"], MIB);
        assert!(workspace.stage(create(2 * MIB)).is_err());
        let target = folder.path().join("output.img");
        workspace.write_reviewed_image(target.clone(), target.clone(), || {});
        assert!(workspace.job.is_none() && !target.exists());
    }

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
