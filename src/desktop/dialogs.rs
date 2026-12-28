use std::path::{Path, PathBuf};

use crate::workspace::{DEFAULT_IMAGE_MIB, Drive, MIB, bytes, default_partition_size};
use crate::{Disk, Operation};
use eframe::egui::{self, Context, Ui};
use wiz_ui::settings::{SettingsPage, SettingsState, SettingsWindow, settings_card, settings_view};
use wiz_ui::{Button, Dropdown, Icon, card, fonts};

use super::Desktop;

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
        id: String,
        name: String,
        size: u64,
    },
    WriteImage(Box<ImageReview>),
}

/// Keep the draft and the precise file name that were presented for approval.
pub(super) struct ImageReview {
    path: PathBuf,
    resolved: PathBuf,
    key: String,
    label: String,
    layout: Disk,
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

    fn show(&self, ui: &mut Ui) {
        let partitions = match self.layout.partitions.len() {
            0 => "No partitions".to_owned(),
            1 => "1 partition".to_owned(),
            count => format!("{count} partitions"),
        };
        let size = self.layout.size_bytes;
        ui.label(fonts::heading(
            ui.ctx(),
            format!("{} · GPT · {partitions}", self.label),
        ));
        ui.label(format!("Image size  ·  {} ({size} bytes)", bytes(size)));
        ui.label("Creates an empty image with this layout. No data is copied, no partitions are formatted and physical drives stay unchanged.");
        card(ui, None, |ui| {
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
        });
        ui.weak("Existing files will never be replaced.");
    }

    fn matches(&self, drive: &Drive) -> bool {
        drive.plan.is_image() && drive.key == self.key && drive.plan.disk() == &self.layout
    }
}

impl Dialog {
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
        let resolved =
            crate::image::check_image_output(&path).map_err(|error| error.to_string())?;
        Ok(Self::WriteImage(Box::new(ImageReview {
            path,
            resolved,
            key: drive.key.clone(),
            label: drive.label(),
            layout: drive.plan.disk().clone(),
        })))
    }

    fn title(&self) -> &'static str {
        match self {
            Self::NewImage { .. } => "New disk image",
            Self::Create { .. } => "New partition",
            Self::Resize { .. } => "Resize partition boundary",
            Self::Delete { .. } => "Queue partition deletion",
            Self::WriteImage(_) => "Review disk image",
        }
    }

    fn action(&self) -> (Icon, &'static str) {
        match self {
            Self::NewImage { .. } => (Icon::Plus, "Create image draft"),
            Self::Create { .. } => (Icon::Plus, "Queue creation"),
            Self::Resize { .. } => (Icon::Edit, "Queue resize"),
            Self::Delete { .. } => (Icon::Trash, "Queue deletion"),
            Self::WriteImage(_) => (Icon::Drive, "Write new image"),
        }
    }

    fn show(&mut self, ui: &mut Ui, drive: Option<&Drive>) {
        if let Some(drive) = drive
            && matches!(
                self,
                Self::Create { .. } | Self::Resize { .. } | Self::Delete { .. }
            )
        {
            let target = format!("{} · {} plan", drive.label(), drive.plan.disk().table);
            ui.add(egui::Label::new(fonts::heading(ui.ctx(), target)).wrap());
        }
        match self {
            Self::NewImage { capacity } => {
                ui.label("Start a blank GPT layout in memory. You’ll choose a file when you’re ready to write the image.");
                capacity.show(ui, None);
                ui.weak("Minimum 2 MiB. Byte values must be multiples of 512.");
            }
            Self::Create {
                name,
                start,
                extent,
                size,
            } => {
                ui.label(format!(
                    "{} available starting at {}",
                    bytes(*extent),
                    bytes(*start)
                ));
                ui.add(
                    wiz_ui::text_edit(ui, name)
                        .hint_text("Partition name (optional)")
                        .desired_width(f32::INFINITY),
                );
                size.show(ui, Some(*extent));
                ui.weak("This adds a partition to the plan only. No filesystem will be created.");
            }
            Self::Resize {
                name,
                old_size,
                maximum,
                size,
                ..
            } => {
                ui.add(egui::Label::new(name.as_str()).wrap());
                ui.label(format!(
                    "Current {}  ·  Maximum {}",
                    bytes(*old_size),
                    bytes(*maximum)
                ));
                size.show(ui, Some(*maximum));
                ui.weak("Only the planned boundary changes. Filesystems and data stay untouched.");
            }
            Self::Delete { name, size, .. } => {
                ui.add(
                    egui::Label::new(format!(
                        "Remove {name} ({}) from the planned layout?",
                        bytes(*size)
                    ))
                    .wrap(),
                );
                ui.weak("The space becomes unallocated in this plan. No data is erased. You can undo this change.");
            }
            Self::WriteImage(review) => review.show(ui),
        }
    }

    fn submit(&self, app: &mut Desktop, ctx: &Context) -> Result<(), String> {
        match self {
            Self::NewImage { capacity } => app.workspace.new_image(capacity.parse()?),
            Self::Create {
                name, start, size, ..
            } => app.workspace.stage(Operation::Create {
                start_bytes: *start,
                size_bytes: size.parse()?,
                name: name.trim().to_owned(),
            }),
            Self::Resize {
                id, old_size, size, ..
            } => {
                let size_bytes = size.parse()?;
                if size_bytes == *old_size {
                    return Err("Choose a different partition size.".into());
                }
                app.workspace.stage(Operation::Resize {
                    partition_id: id.clone(),
                    size_bytes,
                })
            }
            Self::Delete { id, .. } => app.workspace.stage(Operation::Delete {
                partition_id: id.clone(),
            }),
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
        let mut question = wiz_ui::Dialog::new(title, "")
            .width(440.0)
            .yes(label)
            .icon(icon)
            .error(error.as_deref());
        // Keep focus on Cancel. Enter from the file picker must never confirm a write.
        if matches!(dialog, Dialog::Delete { .. } | Dialog::WriteImage(_)) {
            question = question.danger();
        }
        match question.show_with(ctx, |ui| dialog.show(ui, drive)) {
            Some(false) => {
                self.dialog_error = None;
                return;
            }
            Some(true) => match dialog.submit(self, ctx) {
                Ok(()) => {
                    self.dialog_error = None;
                    return;
                }
                Err(error) => self.dialog_error = Some(error),
            },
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
