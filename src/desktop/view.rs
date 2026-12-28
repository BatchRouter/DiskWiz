use crate::PartitionTable;
use crate::workspace::{
    Drive, Region, Selection, bytes, display_name, max_partition_size, operation_label, regions,
};
use eframe::egui::{
    self, Align, Align2, Color32, Frame, Layout, Margin, Rect, RichText, Sense, Stroke, Ui, pos2,
    vec2,
};
use wiz_ui::{Button, Dropdown, Empty, Icon, Notice, Palette, Row};

use super::dialogs::Dialog;
use super::{Desktop, PRODUCT, bootwiz};

mod details;
mod map;

use details::{show_inspector, show_table};
use map::show_map;

#[derive(Default)]
pub(super) struct ViewState {
    compare: bool,
    zoom: bool,
    jump_to_history: bool,
    pub(super) reveal_map: bool,
}

fn compact(ui: &Ui) -> bool {
    let screen = ui.ctx().content_rect();
    screen.height() < 560.0 && screen.width() < 880.0
}

// Names from the platform can be generic (e.g. "Disk 0"). Always retain
// the device identifier alongside a more specific hardware model.
fn device_title(drive: &Drive) -> String {
    let disk = drive.plan.disk();
    if !drive.plan.is_image()
        && !drive.is_inspected()
        && let Some(model) = disk
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        // Windows sometimes puts the vendor only in the friendly name.
        if disk
            .name
            .to_ascii_lowercase()
            .contains(&model.to_ascii_lowercase())
        {
            return disk.name.clone();
        }
        return model.to_owned();
    }
    drive.label()
}

fn mode_badge(ui: &mut Ui, drive: &Drive, enabled: bool) -> bool {
    let palette = wiz_ui::palette(ui.ctx());
    let (icon, kind, hint) = if drive.plan.is_image() {
        (
            Icon::File,
            "Image draft",
            "Write a new image file to save the planned layout.",
        )
    } else if drive.is_inspected() {
        (
            Icon::Lock,
            "Opened image · Read-only",
            "Snapshot of an existing file. Open it again to refresh the partition table.",
        )
    } else {
        (
            Icon::Lock,
            "Physical drive · Read-only",
            "Changes affect the plan only. DiskWiz never writes to the physical drive.",
        )
    };
    let mut close = false;
    if drive.plan.is_image() || drive.is_inspected() {
        let (label, tooltip) = if drive.plan.is_image() {
            (
                "Close draft",
                "Review before closing this draft (Ctrl/⌘ + W)",
            )
        } else {
            (
                "Close image",
                "Close this snapshot and leave the file unchanged (Ctrl/⌘ + W)",
            )
        };
        close = ui
            .add_enabled(enabled, Button::quiet(Icon::Close, label))
            .on_hover_text(tooltip)
            .clicked();
    }
    Frame::new()
        .fill(palette.panel.lerp_to_gamma(palette.accent, 0.12))
        .inner_margin(Margin::symmetric(10, 5))
        .corner_radius(6)
        .show(ui, |ui| {
            ui.label(RichText::new(kind).color(palette.accent).strong());
            wiz_ui::icons::show(ui, icon, 16.0, palette.accent);
        })
        .response
        .on_hover_text(hint);
    close
}

fn surface(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    let palette = wiz_ui::palette(ui.ctx());
    Frame::new()
        .fill(palette.panel)
        .stroke(Stroke::new(1.0_f32, palette.line))
        .corner_radius(9)
        .inner_margin(Margin::symmetric(13, if compact(ui) { 6 } else { 11 }))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if compact(ui) {
                ui.spacing_mut().item_spacing.y = 4.0;
            }
            contents(ui);
        });
}

fn heading(ui: &mut Ui, title: &str, size: f32) {
    ui.label(wiz_ui::fonts::heading(ui.ctx(), title).size(size));
}

fn muted(ui: &mut Ui, label: impl Into<String>) {
    let palette = wiz_ui::palette(ui.ctx());
    ui.label(RichText::new(label.into()).color(palette.muted));
}

// Plain text rows don't need the space reserved for a toolbar button.
fn text_row(ui: &mut Ui, height: f32, contents: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), height),
        Layout::left_to_right(Align::Center),
        contents,
    );
}

impl Desktop {
    pub(super) fn show(&mut self, root: &mut Ui) {
        let palette = wiz_ui::palette(root.ctx());
        let enabled =
            self.workspace.job.is_none() && self.settings.window.is_none() && self.dialog.is_none();
        self.show_header(root, enabled);
        self.show_footer(root, enabled);
        let wide = root.available_width() >= 880.0;
        if wide {
            egui::Panel::left("diskwiz-drives")
                .exact_size(218.0)
                .show_separator_line(false)
                .frame(
                    Frame::new()
                        .fill(palette.panel)
                        .inner_margin(Margin::symmetric(11, 16)),
                )
                .show_inside(root, |ui| self.show_drives(ui, enabled));
        }
        let short = root.available_height() < 400.0;
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(palette.bg)
                    .inner_margin(Margin::symmetric(14, if short { 6 } else { 14 })),
            )
            .show_inside(root, |ui| {
                if !wide {
                    self.show_chooser(ui, enabled);
                    ui.add_space(if short { 2.0 } else { 8.0 });
                }
                let mut workspace = egui::ScrollArea::vertical()
                    .id_salt(("diskwiz-workspace", &self.workspace.current))
                    .auto_shrink([false, false]);
                if std::mem::take(&mut self.view.reveal_map) {
                    workspace = workspace.vertical_scroll_offset(0.0);
                }
                workspace.show(ui, |ui| self.show_workspace(ui, enabled));
            });
    }

    fn show_header(&mut self, root: &mut Ui, enabled: bool) {
        let ctx = root.ctx().clone();
        wiz_ui::Header::new(PRODUCT)
            .window()
            .show_inside(root, |bar| {
                bar.leading(|ui| {
                    if ui
                        .add_enabled(enabled, Button::secondary(Icon::Plus, "New image"))
                        .clicked()
                    {
                        self.open_dialog(Dialog::image(self.settings.default_image_mib));
                    }
                    if ui
                        .add_enabled(enabled, Button::quiet(Icon::Open, "Open image"))
                        .on_hover_text("Inspect an image file read-only (Ctrl/⌘ + O)")
                        .clicked()
                    {
                        self.choose_open_image(&ctx);
                    }
                    let mut refresh = Button::quiet(Icon::Refresh, "Refresh drives");
                    if ctx.content_rect().width() < 790.0 {
                        refresh = refresh.icon_only();
                    }
                    if ui.add_enabled(enabled, refresh).clicked() {
                        self.refresh(&ctx);
                    }
                });
                bar.trailing(|ui| {
                    let mut settings = Button::quiet(Icon::Settings, "Settings");
                    if ui.available_width() < 115.0 {
                        settings = settings.icon_only();
                    }
                    if ui
                        .add_enabled(enabled, settings)
                        .on_hover_text("Open Settings with Ctrl/⌘ + comma")
                        .clicked()
                    {
                        self.settings.open();
                    }
                });
            });
    }

    fn show_drives(&mut self, ui: &mut Ui, enabled: bool) {
        heading(ui, "Storage", 19.0);
        ui.add_space(7.0);
        egui::ScrollArea::vertical()
            .id_salt("diskwiz-inventory")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (image, heading) in [(false, "Physical drives"), (true, "Disk images")] {
                    let mut entries = self
                        .workspace
                        .drives
                        .iter()
                        .filter(|drive| (drive.plan.is_image() || drive.is_inspected()) == image)
                        .peekable();
                    if entries.peek().is_none() {
                        continue;
                    }
                    muted(ui, heading);
                    for drive in entries {
                        let active = Some(&drive.key) == self.workspace.current.as_ref();
                        let disk = drive.plan.disk();
                        let pending = drive.plan.operations().len();
                        let mut text = if drive.is_inspected() {
                            format!("{} · Read-only", bytes(disk.size_bytes))
                        } else if image && pending > 0 {
                            bytes(disk.size_bytes)
                        } else if image {
                            format!("{} · Draft", bytes(disk.size_bytes))
                        } else {
                            format!("{} · {}", bytes(disk.size_bytes), disk.id)
                        };
                        if pending > 0 {
                            text.push_str(&format!(" · {pending} queued"));
                        }
                        let label = device_title(drive);
                        let icon = if image { Icon::File } else { Icon::Drive };
                        let mut row = Row::new(&label)
                            .icon(icon)
                            .line(&text)
                            .chosen(active)
                            .clickable();
                        if drive.disconnected {
                            row = row.error("Disconnected");
                        } else if drive.stale() {
                            row = row.error("Layout changed");
                        }
                        if ui
                            .add_enabled(enabled, row)
                            .on_hover_text(format!("{label}\n{text}"))
                            .clicked()
                            && !active
                        {
                            self.workspace.current = Some(drive.key.clone());
                            self.workspace.notice = None;
                        }
                    }
                    ui.add_space(8.0);
                }
                if self.workspace.drives.is_empty() {
                    muted(
                        ui,
                        if self.workspace.job.is_some() {
                            "Reading drives…"
                        } else {
                            "No drives found"
                        },
                    );
                }
                self.show_warnings(ui);
            });
    }

    fn show_chooser(&mut self, ui: &mut Ui, enabled: bool) {
        ui.horizontal(|ui| {
            if self.workspace.current().is_none() {
                self.show_warnings(ui);
                return;
            }
            let reserve = if self.workspace.current().is_some_and(Drive::is_inspected) {
                362.0
            } else if self
                .workspace
                .current()
                .is_some_and(|drive| drive.plan.is_image())
            {
                265.0
            } else {
                230.0
            } + if self.workspace.warnings.is_empty() {
                0.0
            } else {
                42.0
            };
            let width = (ui.available_width() - reserve).min(440.0);
            let drives: Vec<(Option<String>, String)> = self
                .workspace
                .drives
                .iter()
                .map(|drive| {
                    let disk = drive.plan.disk();
                    let label = if compact(ui) && drive.plan.is_image() {
                        format!(
                            "{} · {} · {}",
                            drive.label(),
                            bytes(disk.size_bytes),
                            disk.table
                        )
                    } else if drive.plan.is_image() || drive.is_inspected() {
                        format!("{} · {}", drive.label(), bytes(disk.size_bytes))
                    } else {
                        format!(
                            "{} · {} · {}",
                            device_title(drive),
                            disk.id,
                            bytes(disk.size_bytes)
                        )
                    };
                    (Some(drive.key.clone()), label)
                })
                .collect();
            let options: Vec<(Option<String>, &str)> = drives
                .iter()
                .map(|(key, label)| (key.clone(), label.as_str()))
                .collect();
            ui.add_enabled_ui(enabled, |ui| {
                let current = &mut self.workspace.current;
                if ui
                    .add(Dropdown::new("Drive", current, &options).width(width))
                    .changed()
                {
                    self.workspace.notice = None;
                    ui.ctx()
                        .request_discard("Update drive picker width for new target");
                }
            });
            self.show_warnings(ui);
            if let Some(drive) = self.workspace.current()
                && ui
                    .with_layout(Layout::right_to_left(Align::Center), |ui| {
                        mode_badge(ui, drive, enabled)
                    })
                    .inner
            {
                self.request_close_image();
            }
        });
    }

    fn show_warnings(&self, ui: &mut Ui) {
        if self.workspace.warnings.is_empty() {
            return;
        }
        let label = format!("Inventory notes ({})", self.workspace.warnings.len());
        let button = if ui.ctx().content_rect().width() < 880.0 {
            Button::icon(Icon::Info, &label)
        } else {
            Button::quiet(Icon::Info, &label)
        };
        wiz_ui::button::menu(ui, button, |ui| {
            egui::ScrollArea::vertical()
                .max_height(280.0)
                .show(ui, |ui| {
                    ui.set_max_width(360.0);
                    for warning in &self.workspace.warnings {
                        ui.label(warning);
                    }
                });
        });
    }

    fn show_footer(&mut self, root: &mut Ui, enabled: bool) {
        let palette = wiz_ui::palette(root.ctx());
        let short = compact(root)
            && self.workspace.job.is_none()
            && !self
                .workspace
                .notice
                .as_ref()
                .is_some_and(|notice| notice.error);
        egui::Panel::bottom("diskwiz-footer")
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(palette.panel)
                    .inner_margin(Margin::symmetric(14, if short { 5 } else { 9 }))
                    .stroke(Stroke::new(1.0_f32, palette.line)),
            )
            .show_inside(root, |ui| {
                let wide = ui.available_width() >= 850.0;
                if short {
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width() - 380.0, 32.0),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                self.show_notice(ui, enabled, true);
                            },
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            self.show_plan_actions(ui, enabled, true)
                        });
                    });
                } else if wide {
                    ui.horizontal(|ui| {
                        let show_image = self
                            .workspace
                            .current()
                            .is_some_and(|drive| drive.plan.is_image());
                        let reserved = if show_image { 495.0 } else { 515.0 };
                        let width = (ui.available_width() - reserved).max(0.0);
                        ui.allocate_ui_with_layout(
                            vec2(width, 32.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                self.show_notice(ui, enabled, false);
                            },
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            self.show_plan_actions(ui, enabled, true)
                        });
                    });
                } else {
                    ui.horizontal_wrapped(|ui| self.show_plan_actions(ui, enabled, false));
                    ui.add_space(3.0);
                    ui.horizontal(|ui| self.show_notice(ui, enabled, false));
                }
            });
    }

    fn show_notice(&mut self, ui: &mut Ui, enabled: bool, stacked: bool) {
        let palette = wiz_ui::palette(ui.ctx());
        let pending = self
            .workspace
            .current()
            .map_or(0, |drive| drive.plan.operations().len());
        if let Some(status) = self.workspace.autosave_status() {
            let warning = status.starts_with("Autosave");
            let color = if warning {
                palette.warning
            } else {
                palette.muted
            };
            let short = status.split_once(". ").map_or(status, |(first, _)| first);
            ui.add(egui::Label::new(RichText::new(short).small().color(color)).truncate())
                .on_hover_text(status);
            if !stacked {
                ui.separator();
            }
        }
        if let Some(job) = &self.workspace.job {
            ui.spinner();
            ui.label(job.label);
        } else if let Some(notice) = &self.workspace.notice {
            if notice.error {
                // A long one scrolls, so that a low window keeps its contents.
                let room = ui.ctx().content_rect().height() * 0.25;
                ui.vertical(|ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("diskwiz-error")
                        .max_height(room)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            let _ = Notice::error(&notice.message).show(ui);
                        });
                });
            } else {
                // Good news stays a line: a box would hide the partition buttons
                // in the smallest window.
                ui.add(
                    egui::Label::new(RichText::new(&notice.message).color(palette.accent))
                        .truncate(),
                )
                .on_hover_text(&notice.message);
            }
        } else if pending > 0 {
            let changes = if pending == 1 { "change" } else { "changes" };
            let link = egui::Link::new(
                RichText::new(format!("{pending} queued {changes}")).color(palette.accent),
            );
            if ui
                .add_enabled(enabled, link)
                .on_hover_text("Show plan history")
                .clicked()
            {
                self.view.jump_to_history = true;
            }
        } else if self
            .workspace
            .current()
            .is_some_and(|drive| drive.plan.is_image())
        {
            muted(ui, "GPT image draft");
        } else {
            let status = if stacked {
                "Read-only access"
            } else if self.workspace.current().is_some_and(Drive::is_inspected) {
                "Opened image · Read-only snapshot"
            } else {
                "Physical drive inventory · Read-only access"
            };
            ui.add(egui::Label::new(RichText::new(status).color(palette.muted)).truncate())
                .on_hover_text(status);
        }
    }

    fn show_plan_actions(&mut self, ui: &mut Ui, enabled: bool, reversed: bool) {
        let drive = self.workspace.current();
        let pending = drive.map_or(0, |drive| drive.plan.operations().len());
        let image = drive.is_some_and(|drive| drive.plan.is_image());
        let physical = drive.is_some_and(|drive| !drive.plan.is_image() && !drive.is_inspected());
        let export = drive.is_some_and(|drive| !drive.stale());
        let redo = drive.is_some_and(|drive| drive.editable() && drive.plan.can_redo());
        let inspected = drive.is_some_and(Drive::is_inspected);
        let short = compact(ui);
        let history = |icon, label| {
            if short {
                Button::icon(icon, label)
            } else {
                Button::quiet(icon, label)
            }
        };
        let actions = if reversed { [2, 1, 3, 0] } else { [0, 3, 1, 2] };
        for action in actions {
            match action {
                0 | 3 if inspected => continue,
                0 if ui
                    .add_enabled(enabled && pending > 0, history(Icon::Back, "Undo"))
                    .on_hover_text("Undo the last queued change (Ctrl/⌘ + Z)")
                    .clicked() =>
                {
                    self.workspace.undo()
                }
                3 if ui
                    .add_enabled(enabled && redo, history(Icon::Forward, "Redo"))
                    .on_hover_text("Redo the next change (Ctrl/⌘ + Shift + Z or Ctrl + Y)")
                    .clicked() =>
                {
                    self.workspace.redo()
                }
                1 if ui
                    .add_enabled(
                        enabled && export,
                        Button::secondary(Icon::Document, "Export plan"),
                    )
                    .clicked() =>
                {
                    self.export()
                }
                2 if image
                    && ui
                        .add_enabled(enabled, Button::primary(Icon::Drive, "Write image…"))
                        .clicked() =>
                {
                    self.choose_image_path()
                }
                2 if physical
                    && ui
                        .add_enabled(enabled, Button::secondary(Icon::Open, "Open BootWiz"))
                        .on_hover_text("Open the separate BootWiz app to make a bootable USB stick")
                        .clicked() =>
                {
                    bootwiz::open(ui.ctx())
                }
                _ => {}
            }
        }
    }

    fn show_workspace(&mut self, ui: &mut Ui, enabled: bool) {
        let Some(drive) = self.workspace.current() else {
            let reading = self.workspace.job.is_some();
            let title = if reading {
                "Reading drives"
            } else {
                "No drive selected"
            };
            let mut empty = Empty::new(
                Icon::Drive,
                title,
                "Choose a physical drive, open an image or create a new GPT image.",
            )
            .button("New disk image");
            if reading {
                empty = empty.loading();
            }
            let create = ui.add_enabled_ui(enabled, |ui| empty.show(ui)).inner;
            if create.is_some_and(|button| button.clicked()) {
                self.open_dialog(Dialog::image(self.settings.default_image_mib));
            }
            return;
        };

        let disk = drive.plan.disk();
        let palette = wiz_ui::palette(ui.ctx());
        let mut close = false;
        if ui.ctx().content_rect().width() >= 880.0 {
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    close = mode_badge(ui, drive, enabled);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let title = device_title(drive);
                        let size = if ui.available_width() < 370.0 {
                            21.0
                        } else {
                            26.0
                        };
                        ui.add(
                            egui::Label::new(wiz_ui::fonts::heading(ui.ctx(), &title).size(size))
                                .truncate(),
                        )
                        .on_hover_text(title);
                    });
                })
            });
        }
        let mut identity = vec![bytes(disk.size_bytes)];
        if drive.is_inspected()
            && let Some(model) = &disk.model
        {
            identity.push(model.clone());
        }
        if !drive.plan.is_image() && !drive.is_inspected() {
            identity.push(disk.id.clone());
            for field in [&disk.media_type, &disk.bus].into_iter().flatten() {
                if !field.trim().is_empty() && !identity.contains(field) {
                    identity.push(field.clone());
                }
            }
        }
        identity.push(disk.table.to_string());
        identity.push(format!("{} bytes per sector", disk.logical_sector_size));
        if drive.is_inspected() {
            let path = disk.id.strip_prefix("image:").unwrap_or(&disk.id);
            identity.push(path.strip_prefix(r"\\?\").unwrap_or(path).to_owned());
        }
        let geometry = identity.join("   ·   ");
        if !compact(ui) || !drive.plan.is_image() {
            ui.add(egui::Label::new(RichText::new(&geometry).color(palette.muted)).truncate())
                .on_hover_text(geometry);
        }
        if drive.disconnected {
            let _ = Notice::warning(
                "The drive is disconnected. Undo queued changes to remove this plan.",
            )
            .show(ui);
        } else if drive.stale() {
            let _ = Notice::warning(
                "The drive layout changed. Undo queued changes to load the latest layout.",
            )
            .show(ui);
        } else if disk.read_only && !drive.is_inspected() {
            let _ = Notice::warning("Planning is disabled for this drive.").show(ui);
        } else if disk.table == PartitionTable::Unknown {
            let _ = Notice::warning(
                "The partition table is unavailable. Planning requires GPT or MBR geometry.",
            )
            .show(ui);
        }
        if !compact(ui) {
            ui.add_space(3.0);
        }
        let layout = regions(&drive.plan);
        let mut selected = drive.selected.clone();
        let mut dialog = None;

        surface(ui, |ui| {
            show_map(
                ui,
                drive,
                &layout,
                &mut selected,
                enabled,
                self.settings.show_map_labels,
                &mut self.view,
            );
            if !compact(ui) {
                ui.add_space(3.0);
            }
            if drive.is_inspected() {
                muted(ui, "Open the file again to refresh this snapshot.");
            } else {
                partition_actions(
                    ui,
                    &layout,
                    selected.as_ref(),
                    enabled && drive.editable(),
                    &mut dialog,
                );
            }
        });
        ui.add_space(3.0);
        if ui.available_width() >= 795.0 {
            ui.horizontal_top(|ui| {
                let inspector_width = 298.0;
                let table_width =
                    ui.available_width() - inspector_width - ui.spacing().item_spacing.x;
                ui.allocate_ui_with_layout(
                    vec2(table_width, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| show_table(ui, drive, &layout, &mut selected, enabled),
                );
                ui.allocate_ui_with_layout(
                    vec2(inspector_width, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| show_inspector(ui, drive, &layout, selected.as_ref()),
                );
            });
        } else {
            show_table(ui, drive, &layout, &mut selected, enabled);
            ui.add_space(3.0);
            show_inspector(ui, drive, &layout, selected.as_ref());
        }
        if !drive.plan.operations().is_empty() || drive.plan.can_redo() {
            ui.add_space(3.0);
            let history = ui.scope(|ui| show_queue(ui, drive));
            if std::mem::take(&mut self.view.jump_to_history) {
                history.response.scroll_to_me(Some(Align::Min));
            }
        }
        if let Some(drive) = self.workspace.current_mut() {
            drive.selected = selected;
        }
        if close {
            self.request_close_image();
        } else if let Some(dialog) = dialog {
            self.open_dialog(dialog);
        }
    }
}

fn partition_actions(
    ui: &mut Ui,
    regions: &[Region<'_>],
    selected: Option<&Selection>,
    enabled: bool,
    dialog: &mut Option<Dialog>,
) {
    let palette = wiz_ui::palette(ui.ctx());
    let region = regions
        .iter()
        .find(|region| Some(&region.selection) == selected);
    let free = region.filter(|region| matches!(region.selection, Selection::Free(_)));
    let partition = region.and_then(Region::editable_partition);
    // At the minimum width the three actions fit, but the selected name may
    // need truncation. Never push it underneath the fixed footer.
    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                enabled && free.is_some(),
                Button::secondary(Icon::Plus, "New partition"),
            )
            .on_hover_text("Plan a partition in the selected unallocated space")
            .clicked()
            && let Some(free) = free
        {
            *dialog = Some(Dialog::create(free.start, free.size));
        }
        if ui
            .add_enabled(
                enabled && partition.is_some(),
                Button::secondary(Icon::Edit, "Resize boundary"),
            )
            .on_hover_text("Plan a new boundary without resizing any filesystem")
            .clicked()
            && let Some(partition) = partition
        {
            *dialog = Some(Dialog::resize(
                partition.id.clone(),
                display_name(partition).to_owned(),
                partition.size_bytes,
                max_partition_size(partition, regions),
            ));
        }
        if ui
            .add_enabled(
                enabled && partition.is_some(),
                Button::quiet(Icon::Trash, "Delete"),
            )
            .on_hover_text("Review the partition before queuing its removal from the plan")
            .clicked()
            && let Some(partition) = partition
        {
            *dialog = Some(Dialog::Delete {
                id: partition.id.clone(),
                name: display_name(partition).to_owned(),
                size: partition.size_bytes,
            });
        }
        if let Some(region) = region
            && ui.available_width() > 48.0
        {
            let reason = match region.partition {
                Some(part) if part.protected => "Protected",
                Some(part) if !part.mount_points.is_empty() => "Mounted",
                _ => "Selected",
            };
            let text = format!("{reason} · {}", region.label());
            let visible = if ui.available_width() >= 170.0 {
                text.as_str()
            } else if reason == "Selected" {
                region.label()
            } else {
                reason
            };
            ui.add(
                egui::Label::new(RichText::new(visible).small().color(palette.muted)).truncate(),
            )
            .on_hover_text(text);
        }
    });
}

fn show_queue(ui: &mut Ui, drive: &Drive) {
    let palette = wiz_ui::palette(ui.ctx());
    let operations = drive.plan.operations();
    let undone = drive.plan.redo_operations();
    surface(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        text_row(ui, 22.0, |ui| {
            wiz_ui::icons::show(ui, Icon::Recent, 17.0, palette.muted);
            heading(ui, "Plan history", 17.0);
            ui.label(RichText::new(format!("{} pending", operations.len())).color(palette.accent));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                muted(
                    ui,
                    if drive.plan.is_image() {
                        "New image file only"
                    } else {
                        "Plan only · Drive unchanged"
                    },
                );
            });
        });
        for (index, operation) in operations.iter().chain(undone.iter().rev()).enumerate() {
            let pending = index < operations.len();
            text_row(ui, 20.0, |ui| {
                muted(ui, format!("{:02}", index + 1));
                let label = operation_label(drive, operation);
                let text = if pending {
                    RichText::new(&label)
                } else {
                    RichText::new(format!("Undone · {label}")).color(palette.muted)
                };
                ui.add(egui::Label::new(text).truncate())
                    .on_hover_text(label);
            });
        }
    });
}
