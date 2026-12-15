use std::path::PathBuf;

use crate::Operation;
use crate::workspace::{DEFAULT_IMAGE_MIB, MIB, bytes, default_partition_size};
use eframe::egui::{self, Context, Ui, vec2};
use wiz_ui::settings::{SettingsPage, SettingsState, settings_card, settings_view};
use wiz_ui::{Button, Icon};

use super::Desktop;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
    Bytes,
    MiB,
    GiB,
}

impl Unit {
    fn label(self) -> &'static str {
        match self {
            Self::Bytes => "bytes",
            Self::MiB => "MiB",
            Self::GiB => "GiB",
        }
    }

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

    fn show(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Size");
            ui.add(wiz_ui::text_edit(ui, &mut self.value).desired_width(108.0));
            egui::ComboBox::from_id_salt("diskwiz-size-unit")
                .width(65.0)
                .selected_text(self.unit.label())
                .show_ui(ui, |ui| {
                    for unit in [Unit::MiB, Unit::GiB, Unit::Bytes] {
                        ui.selectable_value(&mut self.unit, unit, unit.label());
                    }
                });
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
    WriteImage {
        path: PathBuf,
    },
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

    fn title(&self) -> &'static str {
        match self {
            Self::NewImage { .. } => "New disk image",
            Self::Create { .. } => "New partition",
            Self::Resize { .. } => "Resize partition boundary",
            Self::Delete { .. } => "Queue partition deletion",
            Self::WriteImage { .. } => "Write a new image",
        }
    }

    fn action(&self) -> (Icon, &'static str) {
        match self {
            Self::NewImage { .. } => (Icon::Plus, "Create image draft"),
            Self::Create { .. } => (Icon::Plus, "Queue creation"),
            Self::Resize { .. } => (Icon::Edit, "Queue resize"),
            Self::Delete { .. } => (Icon::Trash, "Queue deletion"),
            Self::WriteImage { .. } => (Icon::Drive, "Write new image"),
        }
    }

    fn show(&mut self, ui: &mut Ui, drive_size: Option<u64>) {
        match self {
            Self::NewImage { capacity } => {
                ui.label("Plan partitions for a blank GPT image. The draft stays in memory until you write it to a new file.");
                ui.add_space(5.0);
                capacity.show(ui);
            }
            Self::Create {
                name,
                start,
                extent,
                size,
            } => {
                ui.label(format!("{} available at {}", bytes(*extent), bytes(*start)));
                ui.add_space(5.0);
                ui.add(
                    wiz_ui::text_edit(ui, name)
                        .hint_text("Partition name (optional)")
                        .desired_width(f32::INFINITY),
                );
                size.show(ui);
            }
            Self::Resize {
                name,
                old_size,
                maximum,
                size,
                ..
            } => {
                ui.label(format!(
                    "{name} Â· {} Â· Partition-table geometry",
                    bytes(*old_size)
                ));
                ui.weak(format!("Contiguous capacity {}", bytes(*maximum)));
                ui.add_space(5.0);
                size.show(ui);
            }
            Self::Delete { name, size, .. } => {
                ui.label(format!(
                    "Remove {name} ({}) from the planned layout?",
                    bytes(*size)
                ));
                ui.weak("You can undo this queued operation.");
            }
            Self::WriteImage { path } => {
                if let Some(size) = drive_size {
                    ui.label(format!(
                        "Write the planned GPT layout to a new {} disk image.",
                        bytes(size)
                    ));
                }
                ui.add(egui::Label::new(path.display().to_string()).truncate())
                    .on_hover_text(path.display().to_string());
            }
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
            Self::WriteImage { path } => {
                let ctx = ctx.clone();
                app.workspace
                    .write_image(path.clone(), move || ctx.request_repaint());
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
        let width = (ctx.content_rect().width() - 56.0).clamp(0.0, 478.0);
        let drive_size = self
            .workspace
            .current()
            .map(|drive| drive.plan.disk().size_bytes);
        let modal = egui::Modal::new(egui::Id::new("diskwiz-plan-dialog"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(width);
                ui.label(wiz_ui::fonts::heading(ctx, dialog.title()).size(22.0));
                ui.add_space(5.0);
                dialog.show(ui, drive_size);
                if let Some(error) = &self.dialog_error {
                    ui.colored_label(egui::Color32::from_rgb(255, 155, 158), error);
                }
                ui.add_space(12.0);
                let (icon, label) = dialog.action();
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let submit = ui.add(Button::primary(icon, label)).clicked();
                    let cancel = ui.button("Cancel").clicked();
                    (submit, cancel)
                })
                .inner
            });
        let (submit, cancel) = modal.inner;
        if cancel || modal.should_close() {
            self.dialog_error = None;
            return;
        }
        if submit {
            match dialog.submit(self, ctx) {
                Ok(()) => {
                    self.dialog_error = None;
                    return;
                }
                Err(error) => self.dialog_error = Some(error),
            }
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
        let size = (ctx.content_rect().size() - vec2(56.0, 56.0))
            .min(vec2(880.0, 640.0))
            .max(egui::Vec2::ZERO);
        let modal = egui::Modal::new(egui::Id::new("diskwiz-settings"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(size.x);
                ui.set_height(size.y);
                let close = ui
                    .horizontal(|ui| {
                        ui.label(wiz_ui::fonts::heading(ctx, "Settings").size(22.0));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add(wiz_ui::Button::quiet(wiz_ui::Icon::Close, "Close"))
                                .clicked()
                        })
                        .inner
                    })
                    .inner;
                ui.add_space(6.0);
                settings_view(ui, nav, SETTINGS_PAGES, |ui, page| match page {
                    "display" => settings_card(
                        ui,
                        "Region labels",
                        Some("Labels appear in map segments large enough to fit them."),
                        |ui| {
                            wiz_ui::checkbox(
                                ui,
                                &mut self.show_map_labels,
                                "Show partition labels",
                            );
                        },
                    ),
                    "images" => settings_card(
                        ui,
                        "New image capacity",
                        Some("Initial size for a new image draft in this session."),
                        |ui| {
                            ui.add(
                                egui::DragValue::new(&mut self.default_image_mib)
                                    .range(2..=u64::MAX / MIB)
                                    .suffix(" MiB"),
                            );
                        },
                    ),
                    _ => {}
                });
                close
            });
        if modal.inner || modal.should_close() {
            self.window = None;
        }
    }
}
