//! Desktop-only, opt-in recovery. Only the original layout and the operation
//! queue cross sessions. Output paths, confirmations and jobs never do.

use super::{Disk, Drive, Operation, Plan, Workspace};
use serde::{Deserialize, Serialize};
use std::io;

mod store;
use store::Store;

#[cfg(test)]
mod tests;

const MAX_DRAFTS: usize = 32;
const MAX_OPERATIONS: usize = 4096;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    diskwiz_drafts_version: u8,
    drafts: Vec<Draft>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    source: Source,
    operations: Vec<Operation>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Source {
    Image { size_bytes: u64 },
    Physical { original: Disk },
}

impl Snapshot {
    fn encode<'a>(
        plans: impl Iterator<Item = &'a Plan>,
        append_to_last: Option<&Operation>,
    ) -> Result<Option<Vec<u8>>, String> {
        let mut drafts = Vec::new();
        let mut remaining = MAX_OPERATIONS - usize::from(append_to_last.is_some());
        for plan in plans {
            let operations = plan.operations();
            if drafts.len() == MAX_DRAFTS {
                return Err(
                    "32 saved drafts. Close an image or undo a physical plan first.".into(),
                );
            }
            if operations.len() > remaining {
                return Err(
                    "4,096 saved operations. Undo an operation or close a draft first.".into(),
                );
            }
            remaining -= operations.len();
            let source = if plan.is_image() {
                Source::Image {
                    size_bytes: plan.original().size_bytes,
                }
            } else {
                Source::Physical {
                    original: plan.original().clone(),
                }
            };
            drafts.push(Draft {
                source,
                operations: operations.to_vec(),
            });
        }
        if drafts.is_empty() {
            return Ok(None);
        }
        if let Some(operation) = append_to_last {
            drafts
                .last_mut()
                .unwrap()
                .operations
                .push(operation.clone());
        }
        let bytes = serde_json::to_vec(&Self {
            diskwiz_drafts_version: 1,
            drafts,
        })
        .map_err(|error| error.to_string())?;
        if bytes.len() as u64 > store::LIMIT {
            return Err("Drafts exceed 1 MiB. Undo an operation or close a draft first.".into());
        }
        Ok(Some(bytes))
    }

    fn replay(bytes: &[u8]) -> Result<Vec<Plan>, String> {
        let snapshot: Self = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        if snapshot.diskwiz_drafts_version != 1
            || !(1..=MAX_DRAFTS).contains(&snapshot.drafts.len())
        {
            return Err("Unrecognized recovery file.".into());
        }
        let mut remaining = MAX_OPERATIONS;
        let mut plans = Vec::new();
        for draft in snapshot.drafts {
            remaining = remaining
                .checked_sub(draft.operations.len())
                .ok_or("Too many operations in the recovery file.")?;
            let mut plan = match draft.source {
                Source::Image { size_bytes } => Plan::new_image(size_bytes),
                Source::Physical { original } => {
                    if draft.operations.is_empty() || original.id.trim().is_empty() {
                        return Err("Invalid physical draft.".into());
                    }
                    Plan::new(original)
                }
            }
            .map_err(|error| error.to_string())?;
            for operation in draft.operations {
                plan.stage(operation).map_err(|error| error.to_string())?;
            }
            plans.push(plan);
        }
        Ok(plans)
    }
}

#[derive(Default)]
pub(super) struct Recovery {
    store: Option<Store>,
    status: Option<String>,
    pending: Option<Vec<Plan>>,
    // Keep unmatched physical drafts on disk for another launch, without
    // presenting a missing or changed device as ready for use.
    unmatched: Vec<Plan>,
}

impl Recovery {
    fn open(store: io::Result<Store>) -> Self {
        let result = store.map_err(|error| error.to_string()).and_then(|store| {
            let pending = store.contents().map(Snapshot::replay).transpose()?;
            Ok(Self {
                store: Some(store),
                pending,
                ..Self::default()
            })
        });
        result.unwrap_or_else(|error| Self {
            status: Some(format!("Autosave off. {error}")),
            ..Self::default()
        })
    }
}

impl Workspace {
    pub(crate) fn enable_recovery(&mut self) {
        self.recovery = Recovery::open(Store::local());
    }

    #[cfg(test)]
    pub(crate) fn enable_test_recovery(&mut self, directory: &std::path::Path) {
        self.recovery = Recovery::open(Store::open(directory.to_path_buf()));
    }

    pub(crate) fn autosave_status(&self) -> Option<&str> {
        self.recovery.status.as_deref()
    }

    pub(crate) fn recovery_offer(&self) -> Option<String> {
        let plans = self.recovery.pending.as_ref()?;
        let images = plans.iter().filter(|plan| plan.is_image()).count();
        let physical = plans.len() - images;
        let plural = |count| if count == 1 { "" } else { "s" };
        Some(format!(
            "{images} image draft{}  ·  {physical} physical plan{}",
            plural(images),
            plural(physical)
        ))
    }

    pub(crate) fn defer_recovery(&mut self) {
        if self.recovery.pending.is_some() {
            self.recovery = Recovery {
                status: Some("Autosave paused. Drafts kept for a later session.".into()),
                ..Recovery::default()
            };
        }
    }

    pub(crate) fn discard_drafts(&mut self) -> Result<(), String> {
        if self.recovery.pending.is_none() {
            return Err("No saved drafts to discard.".into());
        }
        self.recovery
            .store
            .as_mut()
            .expect("pending recovery owns the lock")
            .replace(None)
            .map_err(|error| error.to_string())?;
        self.recovery.pending = None;
        self.autosave();
        Ok(())
    }

    pub(crate) fn restore_drafts(&mut self) -> Result<(), String> {
        if self.job.is_some() {
            return Err("Wait for the drive task to finish.".into());
        }
        let plans = self
            .recovery
            .pending
            .take()
            .ok_or("No saved drafts to restore.")?;
        let mut first = None;
        for plan in plans {
            let key = if plan.is_image() {
                self.images += 1;
                let key = format!("image:{}", self.images);
                self.drives.push(Drive::new(key.clone(), None, plan));
                key
            } else {
                let mut candidates = self.drives.iter_mut().filter(|drive| {
                    drive
                        .base
                        .as_ref()
                        .is_some_and(|disk| disk.id == plan.original().id)
                });
                let Some(drive) = candidates.next().filter(|drive| {
                    candidates.next().is_none()
                        && drive.editable()
                        && drive.plan.original() == plan.original()
                        && drive.plan.operations().is_empty()
                        && !drive.plan.can_redo()
                }) else {
                    self.recovery.unmatched.push(plan);
                    continue;
                };
                drive.plan = plan;
                Self::after_edit(drive);
                drive.key.clone()
            };
            first.get_or_insert(key);
        }
        if first.is_some() {
            self.current = first;
            self.notify("Restored saved drafts for review.", false);
        } else {
            self.notify(
                "No matching drives. Saved drafts kept for a future launch.",
                true,
            );
        }
        self.autosave();
        Ok(())
    }

    fn drafts<'a>(&'a self, excluding: Option<&'a str>) -> impl Iterator<Item = &'a Plan> {
        self.drives
            .iter()
            .filter(move |drive| excluding != Some(drive.key.as_str()))
            .filter(|drive| {
                drive.plan.is_image()
                    || (drive.base.is_some() && !drive.plan.operations().is_empty())
            })
            .map(|drive| &drive.plan)
            .chain(&self.recovery.unmatched)
    }

    // Test the exact serialized size before changing the queue, including when
    // redo revives a physical plan after its last operation was undone.
    pub(super) fn check_growth(&self, plan: &Plan, edit: Option<&Operation>) -> Result<(), String> {
        if self.recovery.store.is_none() {
            return Ok(());
        }
        if self.recovery.pending.is_some() {
            return Err("Choose what to do with saved drafts first.".into());
        }
        let current = edit.and(self.current.as_deref());
        let plans = self.drafts(current).chain(std::iter::once(plan));
        Snapshot::encode(plans, edit).map(|_| ())
    }

    pub(super) fn autosave(&mut self) {
        let _ = self.save_drafts(None);
    }

    pub(super) fn save_drafts(&mut self, closing: Option<&str>) -> Result<(), String> {
        if self.recovery.store.is_none() {
            return Ok(());
        }
        if self.recovery.pending.is_some() {
            return Err("Choose what to do with saved drafts first.".into());
        }
        let data = Snapshot::encode(self.drafts(closing), None);
        let store = self.recovery.store.as_mut().expect("autosave enabled");
        let result = data.and_then(|data| store.replace(data).map_err(|error| error.to_string()));
        self.recovery.status = match &result {
            Err(error) => Some(format!("Autosave failed. {error}")),
            Ok(()) if !self.recovery.unmatched.is_empty() => Some(format!(
                "Unmatched drafts kept. {} saved for a future launch.",
                self.recovery.unmatched.len()
            )),
            Ok(()) if store.contents().is_some() => Some("Drafts saved locally".into()),
            Ok(()) => None,
        };
        result
    }
}
