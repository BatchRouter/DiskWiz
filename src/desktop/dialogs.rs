use std::path::{Path, PathBuf};

use crate::workspace::{DEFAULT_IMAGE_MIB, Drive, MIB, bytes, default_partition_size};
use crate::{Disk, Operation, Partition};
use eframe::egui::{self, Context, Ui};
use wiz_ui::settings::{SettingsPage, SettingsState, SettingsWindow, settings_card, settings_view};
use wiz_ui::{Button, Dropdown, Icon, card, fonts};

use super::Desktop;

mod geometry;
mod review;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
    Bytes,
    MiB,
    GiB,
}

impl Unit {
    fn bytes(self) -> u64 {
        match self {
            Self::Bytes => 1,
            Self::MiB => MIB,
            Self::GiB => 1024 * MIB,
        }
    }
}

pub(super) struct Size {
    value: String,
    unit: Unit,
}

impl Size {
    pub(super) fn new(bytes: u64) -> Self {
        let unit = if bytes.is_multiple_of(Unit::GiB.bytes()) {
            Unit::GiB
        } else if bytes.is_multiple_of(MIB) {
            Unit::MiB
        } else {
            Unit::Bytes
        };
        Self {
            value: (bytes / unit.bytes()).to_string(),
            unit,
        }
    }

    fn parse(&self) -> Result<u64, String> {
        self.value
            .trim()
            .parse::<u64>()
            .ok()
            .and_then(|value| value.checked_mul(self.unit.bytes()))
            .filter(|value| *value > 0)
            .ok_or_else(|| "Enter a positive whole number that fits in the selected unit.".into())
    }

    fn image_capacity(&self) -> Result<u64, String> {
        let capacity = self.parse()?;
        if !(2 * MIB..=i64::MAX as u64).contains(&capacity) || !capacity.is_multiple_of(512) {
            return Err("Use at least 2 MiB, in 512-byte steps, below 8 EiB.".into());
        }
        Ok(capacity)
    }

    fn show(&mut self, ui: &mut Ui, maximum: Option<u64>) {
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("Size");
            ui.add(wiz_ui::text_edit(ui, &mut self.value).desired_width(178.0))
                .labelled_by(label.id);
            let units = [
                (Unit::MiB, "MiB"),
                (Unit::GiB, "GiB"),
                (Unit::Bytes, "bytes"),
            ];
            ui.add(Dropdown::new("Unit", &mut self.unit, &units));
            if let Some(maximum) = maximum
                && ui
                    .add(Button::quiet(Icon::Plus, "Use max"))
                    .on_hover_text(format!("Use all {maximum} available bytes"))
                    .clicked()
            {
                *self = Self::new(maximum);
            }
        });
    }
}

pub(super) enum Dialog {
    NewImage {
        capacity: Size,
    },
    Create {
        name: String,
        start: u64,
        extent: u64,
        size: Size,
    },
    Resize {
        id: String,
        name: String,
        old_size: u64,
        maximum: u64,
        size: Size,
    },
    Delete {
        partition: Box<Partition>,
        acknowledged: bool,
    },
    Review(Box<review::Review>),
    WriteImage(Box<ImageReview>),
    CloseDraft {
        key: String,
        label: String,
    },
    Recovery {
        summary: String,
    },
    DiscardRecovery {
        summary: String,
    },
}

/// Keep the draft and the precise file name that were presented for approval.
pub(super) struct ImageReview {
    path: PathBuf,
    resolved: PathBuf,
    key: String,
    label: String,
    layout: Disk,
    available: u64,
    usable: u64,
    partition_page: usize,
}

impl ImageReview {
    /// Hide only the Windows extended-length prefix. Keep the original
    /// canonical path intact for the writer's destination check.
    fn resolved_for_display(&self) -> &Path {
        #[cfg(windows)]
        if let Some(local) = self
            .resolved
            .to_str()
            .and_then(|path| path.strip_prefix(r"\\?\"))
        {
            return Path::new(local);
        }
        &self.resolved
    }

    fn show(&mut self, ui: &mut Ui) {
        let partitions = match self.layout.partitions.len() {
            0 => "No partitions".to_owned(),
            1 => "1 partition".to_owned(),
            count => format!("{count} partitions"),
        };
        let size = self.layout.size_bytes;
        // A temporary folder can have a longer canonical path on another OS.
        // Keep both paths readable and pagination above the fixed actions.
        let short = ui.ctx().content_rect().height() < 600.0;
        if short {
            ui.spacing_mut().item_spacing.y = 3.0;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(fonts::heading(
                ui.ctx(),
                format!("{} · GPT · {partitions}", self.label),
            ));
            ui.label(format!("Image size  ·  {} ({size} bytes)", bytes(size)));
        });
        ui.label(format!(
            "Usable for partitions  ·  {}   /   Free at destination  ·  {}",
            bytes(self.usable),
            bytes(self.available)
        ))
        .on_hover_text(format!(
            "{} usable bytes in the image\n{} available bytes at review",
            self.usable, self.available
        ));
        let destination = |ui: &mut Ui| {
            ui.label(fonts::heading(ui.ctx(), "New file"));
            ui.add(
                egui::Label::new(self.path.display().to_string())
                    .wrap()
                    .selectable(true),
            );
            let resolved = self.resolved_for_display();
            if resolved != self.path {
                ui.label(fonts::heading(ui.ctx(), "Resolved destination"));
                ui.add(
                    egui::Label::new(resolved.display().to_string())
                        .wrap()
                        .selectable(true),
                );
            }
        };
        if short {
            let palette = wiz_ui::palette(ui.ctx());
            egui::Frame::new()
                .inner_margin(6)
                .corner_radius(6)
                .fill(palette.panel)
                .stroke(egui::Stroke::new(1.0_f32, palette.line))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    destination(ui);
                });
        } else {
            card(ui, None, destination);
        }
        ui.label("GPT verification is automatic. Existing files are never replaced.");
        ui.label("No filesystems or data are copied. Physical drives stay unchanged.");
        self.show_partitions(ui);
    }

    fn show_partitions(&mut self, ui: &mut Ui) {
        let partitions = &self.layout.partitions;
        if partitions.is_empty() {
            return;
        }
        // The DesignWiz dialog already scrolls for long paths. Page the list
        // so browsing a large GPT keeps the warning and destination in place.
        let rows = if ui.ctx().content_rect().height() < 600.0 {
            2
        } else {
            6
        };
        let pages = partitions.len().div_ceil(rows);
        self.partition_page = self.partition_page.min(pages - 1);
        if pages > 1 {
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        self.partition_page > 0,
                        Button::quiet(Icon::Back, "Previous"),
                    )
                    .clicked()
                {
                    self.partition_page -= 1;
                }
                ui.label(format!("Page {} of {pages}", self.partition_page + 1));
                if ui
                    .add_enabled(
                        self.partition_page + 1 < pages,
                        Button::quiet(Icon::Forward, "Next"),
                    )
                    .clicked()
                {
                    self.partition_page += 1;
                }
            });
        } else {
            ui.separator();
        }
        let start = self.partition_page * rows;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            let line = ui.text_style_height(&egui::TextStyle::Body);
            if pages > 1 {
                // Keep the action buttons still on the shorter last page.
                ui.set_min_height(rows as f32 * (line + 3.0) - 3.0);
            }
            for (index, part) in partitions.iter().enumerate().skip(start).take(rows) {
                let name = if part.name.trim().is_empty() {
                    "Unnamed partition"
                } else {
                    &part.name
                };
                let label = format!("{}.  {name}  ·  {}", index + 1, bytes(part.size_bytes));
                ui.add(egui::Label::new(label).wrap())
                    .on_hover_text(format!(
                        "Starts at byte {}\n{} bytes",
                        part.start_bytes, part.size_bytes
                    ));
            }
        });
    }

    fn matches(&self, drive: &Drive) -> bool {
        drive.plan.is_image() && drive.key == self.key && drive.plan.disk() == &self.layout
    }
}

impl Dialog {
    pub(super) fn delete(partition: &Partition) -> Self {
        Self::Delete {
            partition: Box::new(partition.clone()),
            acknowledged: false,
        }
    }

    pub(super) fn image(size_mib: u64) -> Self {
        Self::NewImage {
            capacity: Size::new(size_mib * MIB),
        }
    }

    pub(super) fn create(start: u64, extent: u64) -> Self {
        Self::Create {
            name: String::new(),
            start,
            extent,
            size: Size::new(default_partition_size(extent)),
        }
    }

    pub(super) fn resize(id: String, name: String, old_size: u64, maximum: u64) -> Self {
        Self::Resize {
            id,
            name,
            old_size,
            maximum,
            size: Size::new(old_size),
        }
    }

    pub(super) fn write_image(drive: &Drive, path: PathBuf) -> Result<Self, String> {
        if !drive.plan.is_image() {
            return Err("Choose an image draft first.".into());
        }
        let usable = drive
            .plan
            .usable_extent()
            .ok_or("No usable GPT space.")?
            .size_bytes;
        let (resolved, available) =
            crate::image::check_image_output(&path, drive.plan.disk().size_bytes)
                .map_err(|error| error.to_string())?;
        Ok(Self::WriteImage(Box::new(ImageReview {
            path,
            resolved,
            key: drive.key.clone(),
            label: drive.label(),
            layout: drive.plan.disk().clone(),
            available,
            usable,
            partition_page: 0,
        })))
    }

    fn title(&self) -> &'static str {
        match self {
            Self::NewImage { .. } => "New disk image",
            Self::Create { .. } => "New partition",
            Self::Resize { .. } => "Resize partition boundary",
            Self::Delete { .. } => "Delete partition?",
            Self::Review(_) => "Review drive changes",
            Self::WriteImage(_) => "Review disk image",
            Self::CloseDraft { .. } => "Close image draft?",
            Self::Recovery { .. } => "Restore saved drafts?",
            Self::DiscardRecovery { .. } => "Discard saved drafts?",
        }
    }

    fn action(&self) -> (Icon, &'static str) {
        match self {
            Self::NewImage { .. } => (Icon::Plus, "Create image draft"),
            Self::Create { .. } => (Icon::Plus, "Queue creation"),
            Self::Resize { .. } => (Icon::Edit, "Queue resize"),
            Self::Delete { .. } => (Icon::Trash, "Queue deletion"),
            Self::Review(_) => (Icon::Check, "Done"),
            Self::WriteImage(_) => (Icon::Drive, "Write new image"),
            Self::CloseDraft { .. } => (Icon::Close, "Close draft"),
            Self::Recovery { .. } => (Icon::Recovery, "Restore"),
            Self::DiscardRecovery { .. } => (Icon::Trash, "Discard drafts"),
        }
    }

    fn ready(&self, drive: Option<&Drive>) -> bool {
        match self {
            Self::Review(review) => review.ready(drive),
            Self::Delete {
                partition,
                acknowledged,
            } => review::deletion(drive, partition, *acknowledged).is_ok(),
            Self::NewImage { capacity } => capacity.image_capacity().is_ok(),
            Self::Create { size, extent, .. } => size.partition_bytes(drive, *extent).is_ok(),
            Self::Resize {
                size,
                maximum,
                old_size,
                ..
            } => size
                .partition_bytes(drive, *maximum)
                .is_ok_and(|value| value != *old_size),
            _ => true,
        }
    }

    fn show(&mut self, ui: &mut Ui, drive: Option<&Drive>) {
        if let Some(drive) = drive
            && matches!(
                self,
                Self::Create { .. } | Self::Resize { .. } | Self::Delete { .. }
            )
        {
            let target = format!(
                "{} · {} · {}",
                drive.label(),
                drive.key,
                drive.plan.disk().table
            );
            ui.add(egui::Label::new(fonts::heading(ui.ctx(), target)).wrap());
        }
        match self {
            Self::NewImage { capacity } => {
                ui.label("Start a blank GPT layout in memory. You’ll choose a file when you’re ready to write the image.");
                capacity.show(ui, None);
                match capacity.image_capacity() {
                    Ok(value) => {
                        ui.weak(format!(
                            "{} bytes  ·  Minimum 2 MiB  ·  512-byte sectors",
                            value
                        ));
                    }
                    Err(error) => {
                        ui.colored_label(wiz_ui::palette(ui.ctx()).danger, error);
                    }
                }
            }
            Self::Create {
                name,
                start,
                extent,
                size,
            } => {
                if drive.is_some_and(|drive| drive.plan.is_image()) {
                    ui.add(
                        wiz_ui::text_edit(ui, name)
                            .hint_text("Partition name (optional)")
                            .desired_width(f32::INFINITY),
                    );
                }
                size.partition_editor(ui, drive, *start, *extent, None);
                ui.weak("Preview a new partition in the layout. The drive stays unchanged.");
            }
            Self::Resize {
                name,
                old_size,
                maximum,
                size,
                id,
            } => {
                ui.add(egui::Label::new(name.as_str()).wrap());
                if let Some(partition) = drive
                    .and_then(|drive| drive.plan.disk().partitions.iter().find(|p| p.id == *id))
                {
                    size.partition_editor(
                        ui,
                        drive,
                        partition.start_bytes,
                        *maximum,
                        Some(*old_size),
                    );
                    ui.weak("This changes the planned size only.");
                } else {
                    ui.label("Partition unavailable. Cancel and select a partition again.");
                }
            }
            Self::Delete {
                partition,
                acknowledged,
            } => review::show_delete(ui, drive, partition, acknowledged),
            Self::Review(review) => review.show(ui),
            Self::WriteImage(review) => review.show(ui),
            Self::CloseDraft { label, .. } => {
                ui.add(egui::Label::new(fonts::heading(ui.ctx(), label.as_str())).wrap());
                ui.label("Closing this draft removes its queued edits and local recovery copy. This cannot be undone.");
                ui.weak("Existing files and physical drives stay unchanged.");
            }
            Self::Recovery { summary } => {
                ui.label(fonts::heading(ui.ctx(), summary.as_str()));
                ui.label("Restore drafts for review. Changes for missing or changed drives stay saved. Nothing is written to the selected drive or image.");
                ui.label(
                    "Review the restored plan before exporting it. Physical drives stay read-only.",
                );
                ui.label(fonts::heading(
                    ui.ctx(),
                    "Later keeps these drafts and pauses autosave for this session.",
                ));
            }
            Self::DiscardRecovery { summary } => {
                ui.label(fonts::heading(ui.ctx(), summary.as_str()));
                ui.label("This permanently removes all saved drafts, including changes for disconnected drives. Existing image files and physical drives stay unchanged.");
                ui.label(fonts::heading(
                    ui.ctx(),
                    "Later keeps these drafts and pauses autosave for this session.",
                ));
            }
        }
    }

    fn submit(&self, app: &mut Desktop, ctx: &Context) -> Result<(), String> {
        match self {
            Self::CloseDraft { key, .. } => app.workspace.close_image(key),
            Self::Recovery { .. } => app.workspace.restore_drafts(),
            Self::DiscardRecovery { .. } => app.workspace.discard_drafts(),
            Self::NewImage { capacity } => app.workspace.new_image(capacity.image_capacity()?),
            Self::Create {
                name,
                start,
                size,
                extent,
            } => app.workspace.stage(Operation::Create {
                start_bytes: *start,
                size_bytes: size.partition_bytes(app.workspace.current(), *extent)?,
                name: name.trim().to_owned(),
            }),
            Self::Resize {
                id,
                old_size,
                size,
                maximum,
                ..
            } => {
                let size_bytes = size.partition_bytes(app.workspace.current(), *maximum)?;
                if size_bytes == *old_size {
                    return Err("Choose a different partition size.".into());
                }
                app.workspace.stage(Operation::Resize {
                    partition_id: id.clone(),
                    size_bytes,
                })
            }
            Self::Delete {
                partition,
                acknowledged,
            } => app.workspace.stage(review::deletion(
                app.workspace.current(),
                partition,
                *acknowledged,
            )?),
            Self::Review(_) => Ok(()),
            Self::WriteImage(review) => {
                if app.workspace.job.is_some() {
                    return Err("Wait for the current task to finish.".into());
                }
                if !app
                    .workspace
                    .current()
                    .is_some_and(|drive| review.matches(drive))
                {
                    return Err(
                        "The draft changed. Cancel and review the current image again.".into(),
                    );
                }
                let ctx = ctx.clone();
                app.workspace.write_reviewed_image(
                    review.path.clone(),
                    review.resolved.clone(),
                    move || ctx.request_repaint(),
                );
                Ok(())
            }
        }
    }
}

impl Desktop {
    pub(super) fn open_dialog(&mut self, dialog: Dialog) {
        self.dialog = Some(dialog);
        self.dialog_error = None;
    }

    pub(super) fn show_dialog(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let drive = self.workspace.current();
        let (icon, label) = dialog.action();
        let title = dialog.title();
        let error = self.dialog_error.clone();
        let recovery = matches!(
            dialog,
            Dialog::Recovery { .. } | Dialog::DiscardRecovery { .. }
        );
        let mut question = wiz_ui::Dialog::new(title, "")
            .width(500.0)
            .yes(label)
            .no(if recovery {
                "Later"
            } else if matches!(dialog, Dialog::Review(_)) {
                "Back"
            } else {
                "Cancel"
            })
            .icon(icon)
            .ready(dialog.ready(drive))
            .error(error.as_deref());
        // Keep focus on Cancel. Enter from the file picker must never confirm a write.
        if matches!(
            dialog,
            Dialog::Delete { .. }
                | Dialog::WriteImage(_)
                | Dialog::DiscardRecovery { .. }
                | Dialog::CloseDraft { .. }
        ) {
            question = question.danger();
        }
        let mut discard = false;
        let answer = question.show_with(ctx, |ui| {
            dialog.show(ui, drive);
            if matches!(dialog, Dialog::Recovery { .. }) {
                // Skip the dialog's initial auto-focus on the first field so
                // Later receives it instead of the discard button.
                ui.memory_mut(|memory| {
                    if memory.focused().is_none() {
                        memory.move_focus(egui::FocusDirection::None);
                    }
                });
                discard = ui.add(Button::quiet(Icon::Trash, "Discard…")).clicked();
            }
        });
        match answer {
            Some(false) => {
                if recovery {
                    self.workspace.defer_recovery();
                }
                self.dialog_error = None;
                return;
            }
            Some(true) => match dialog.submit(self, ctx) {
                Ok(()) => {
                    // Keep the new layout and its controls in view even in a short window.
                    self.view.reveal_map = matches!(
                        dialog,
                        Dialog::Create { .. } | Dialog::Resize { .. } | Dialog::Delete { .. }
                    );
                    self.dialog_error = None;
                    return;
                }
                Err(error) => self.dialog_error = Some(error),
            },
            None if discard => {
                if let Dialog::Recovery { summary } = dialog {
                    self.open_dialog(Dialog::DiscardRecovery { summary });
                    return;
                }
            }
            None => {}
        }
        self.dialog = Some(dialog);
    }
}

const SETTINGS_PAGES: &[SettingsPage<'static>] = &[
    SettingsPage {
        id: "display",
        title: "Partition map",
        keywords: &["display", "labels", "regions", "names"],
    },
    SettingsPage {
        id: "images",
        title: "Disk images",
        keywords: &["GPT", "default capacity", "size", "new image"],
    },
];

pub(super) struct Settings {
    pub(super) window: Option<SettingsState>,
    pub(super) show_map_labels: bool,
    pub(super) default_image_mib: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            window: None,
            show_map_labels: true,
            default_image_mib: DEFAULT_IMAGE_MIB,
        }
    }
}

impl Settings {
    pub(super) fn open(&mut self) {
        self.window = Some(SettingsState::default());
    }

    pub(super) fn show(&mut self, ctx: &Context) {
        let Some(nav) = &mut self.window else { return };
        let close = SettingsWindow::new().show(ctx, |ui| {
            settings_view(ui, nav, SETTINGS_PAGES, |ui, page| match page {
                "display" => settings_card(
                    ui,
                    "Region labels",
                    Some("Labels appear in map segments large enough to fit them."),
                    |ui| {
                        wiz_ui::checkbox(ui, &mut self.show_map_labels, "Show partition labels");
                    },
                ),
                "images" => settings_card(
                    ui,
                    "New image capacity",
                    Some("Initial size for a new image draft in this session."),
                    |ui| {
                        ui.add(
                            egui::DragValue::new(&mut self.default_image_mib)
                                .range(2..=i64::MAX as u64 / MIB)
                                .suffix(" MiB"),
                        );
                    },
                ),
                _ => {}
            });
        });
        if close {
            self.window = None;
        }
    }
}
