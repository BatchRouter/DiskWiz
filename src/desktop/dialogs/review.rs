//! Render the proposed changes to a read-only drive. This dialog cannot start a job.
use super::{Dialog, Drive, Operation, Partition, bytes};
use crate::Plan;
use crate::workspace::{Workspace, display_name};
use eframe::egui::Ui;
use wiz_ui::{fonts, palette};

fn protected(part: &Partition) -> bool {
    part.protected || !part.mount_points.is_empty()
}

fn warning(part: &Partition) -> String {
    let reason = part
        .protection_reason
        .as_deref()
        .unwrap_or("This partition is protected.");
    let mut detail = reason.to_owned();
    if !part.mount_points.is_empty() {
        let paths = part.mount_points.join(", ");
        if !reason.contains(&paths) {
            detail.push_str(&format!(" Mounted at {paths}."));
        }
    }
    detail
}

pub(super) fn show_delete(
    ui: &mut Ui,
    drive: Option<&Drive>,
    part: &Partition,
    acknowledged: &mut bool,
) {
    ui.label(format!(
        "{}  ·  {}  ·  {}",
        display_name(part),
        bytes(part.size_bytes),
        part.id
    ));
    if drive.is_some_and(|d| d.plan.is_image()) {
        ui.label("Remove this partition from the new image? You can undo this before writing.");
        return;
    }
    let colors = palette(ui.ctx());
    if protected(part) {
        ui.colored_label(colors.warning, warning(part));
        ui.colored_label(colors.danger, "Removing this partition on a real drive could prevent startup or recovery and make its files inaccessible.");
        ui.checkbox(
            acknowledged,
            "I understand the risk of deleting this protected partition.",
        );
    } else {
        ui.colored_label(
            colors.danger,
            "On a real drive, removing this partition could make its files inaccessible.",
        );
    }
    ui.label("You can undo this preview or export the plan. The drive stays unchanged.");
}

pub(super) fn deletion(
    drive: Option<&Drive>,
    part: &Partition,
    acknowledged: bool,
) -> Result<Operation, String> {
    let drive = drive
        .filter(|d| d.editable() && d.plan.disk().partitions.contains(part))
        .ok_or("The partition changed. Cancel and select it again.")?;
    if part.write_blocked {
        return Err("Windows is using or write-protecting this partition.".into());
    }
    let partition_id = part.id.clone();
    if protected(part) {
        if !acknowledged || drive.plan.is_image() {
            return Err("Acknowledge the protected partition warning first.".into());
        }
        Ok(Operation::DeleteProtected { partition_id })
    } else {
        Ok(Operation::Delete { partition_id })
    }
}

pub(in crate::desktop) struct Review {
    plan: Plan,
    lines: Vec<String>,
}

impl Dialog {
    pub(in crate::desktop) fn review_changes(workspace: &Workspace) -> Result<Self, String> {
        let drive = workspace
            .current()
            .filter(|d| d.editable() && !d.plan.is_image())
            .ok_or("Refresh drives and select a current physical drive.")?;
        let plan = &drive.plan;
        if plan.operations().is_empty() {
            return Err("Stage an edit before reviewing the layout.".into());
        }
        Ok(Self::Review(Box::new(Review::new(plan)?)))
    }
}

impl Review {
    fn new(plan: &Plan) -> Result<Self, String> {
        let mut current = plan.original_plan();
        let mut lines = Vec::new();

        for op in plan.operations() {
            let find = |id: &str| {
                current
                    .disk()
                    .partitions
                    .iter()
                    .find(|p| p.id == id)
                    .ok_or("The target partition is missing. Refresh and review your changes.")
            };
            lines.push(match op {
                Operation::Create {
                    start_bytes,
                    size_bytes,
                    ..
                } => format!(
                    "Create unformatted partition · {} ({size_bytes} bytes) at byte {start_bytes}",
                    bytes(*size_bytes)
                ),
                Operation::Resize {
                    partition_id,
                    size_bytes,
                } => {
                    let part = find(partition_id)?;
                    format!(
                        "Resize {} ({partition_id}) · {} → {} ({size_bytes} bytes) at byte {}. Filesystem contents stay unchanged.",
                        display_name(part),
                        bytes(part.size_bytes),
                        bytes(*size_bytes),
                        part.start_bytes
                    )
                }
                Operation::Delete { partition_id }
                | Operation::DeleteProtected { partition_id } => {

                    let part = find(partition_id)?;
                    let action = if protected(part) {
                        "Delete protected partition"
                    } else {
                        "Delete"
                    };
                    let mut line = format!(
                        "{action} {} ({partition_id}) · {} at byte {}",
                        display_name(part),
                        bytes(part.size_bytes),
                        part.start_bytes
                    );
                    if protected(part) {
                        line.push_str(&format!("\n{}", warning(part)));
                    }
                    line
                }
            });
            current.stage(op.clone()).map_err(|e| e.to_string())?;
        }
        if current.disk() != plan.disk() {
            return Err("The layout changed. Review the drive again.".into());
        }
        Ok(Self {
            plan: plan.clone(),
            lines,
        })
    }

    pub(super) fn ready(&self, drive: Option<&Drive>) -> bool {
        drive.is_some_and(|d| {
            d.editable()
                && !d.plan.is_image()
                && !self.plan.operations().is_empty()
                && d.plan.original() == self.plan.original()
                && d.plan.disk() == self.plan.disk()
                && d.plan.operations() == self.plan.operations()
        })
    }

    pub(super) fn show(&self, ui: &mut Ui) {
        let disk = self.plan.original();
        let palette = palette(ui.ctx());
        ui.label(fonts::heading(
            ui.ctx(),
            format!("{} · {} · {}", disk.name, disk.id, bytes(disk.size_bytes)),
        ));
        ui.label(format!(
            "{} · {} · {} bytes",
            disk.bus.as_deref().unwrap_or("Physical drive"),
            disk.table,
            disk.size_bytes
        ));
        ui.separator();

        for (index, line) in self.lines.iter().enumerate() {
            let color = match self.plan.operations()[index] {
                Operation::Delete { .. } | Operation::DeleteProtected { .. } => palette.danger,
                _ => palette.text,
            };
            ui.colored_label(color, format!("{}.  {line}", index + 1));
        }
        ui.separator();
        ui.label(
            "Choose Export changes to save this plan as JSON. Physical drives stay read-only.",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Inventory, workspace::MIB};

    fn pending() -> Workspace {
        let mut layout = Plan::new_image(64 * MIB).unwrap();
        layout
            .stage(Operation::Create {
                start_bytes: MIB,
                size_bytes: 8 * MIB,
                name: "Recovery".into(),
            })
            .unwrap();
        let mut disk = layout.disk().clone();
        disk.id = "disk-3".into();
        let part = &mut disk.partitions[0];
        part.id = "disk-3-partition-1".into();
        part.protected = true;
        part.mount_points = vec!["G:\\".into()];
        let part = part.clone();
        let mut workspace = Workspace::default();
        workspace.replace_inventory(Inventory {
            disks: vec![disk],
            warnings: vec![],
        });
        assert!(Dialog::review_changes(&workspace).is_err());
        assert!(deletion(workspace.current(), &part, false).is_err());
        let mut stale = part.clone();
        stale.size_bytes += MIB;
        assert!(deletion(workspace.current(), &stale, true).is_err());
        let op = deletion(workspace.current(), &part, true).unwrap();
        assert!(matches!(op, Operation::DeleteProtected { .. }));
        workspace.stage(op).unwrap();
        workspace
    }

    #[test]
    fn protected_preview_is_bound_to_the_layout_and_keeps_all_queue_entries() {
        let mut workspace = pending();
        let review = Review::new(&workspace.current().unwrap().plan).unwrap();
        assert!(review.lines[0].contains("Delete protected"));
        assert!(review.lines[0].contains("G:\\"));
        assert!(review.ready(workspace.current()));
        assert!(workspace.job.is_none());
        assert_eq!(workspace.current().unwrap().plan.operations().len(), 1);
        workspace.undo();
        assert!(!review.ready(workspace.current()));
    }
}
