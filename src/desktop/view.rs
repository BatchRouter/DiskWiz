use crate::PartitionTable;
use crate::workspace::{
    Drive, Region, Selection, bytes, display_name, max_partition_size, operation_label, regions,
};
use eframe::egui::{
    self, Align, Align2, Color32, Frame, Layout, Margin, Rect, RichText, Sense, Stroke, Ui, pos2,
    vec2,
};
use wiz_ui::{Button, Dropdown, Empty, Icon, Notice, Palette, Row, card};

use super::dialogs::Dialog;
use super::{Desktop, PRODUCT, bootwiz};

fn region_color(region: &Region<'_>, palette: &Palette) -> Color32 {
    match &region.selection {
        Selection::Free(_) => palette.surface,
        Selection::Reserved(_) => palette.line,
        Selection::Partition(id) => {
            let fs = region
                .partition
                .and_then(|partition| partition.filesystem.as_deref())
                .unwrap_or_default()
                .to_ascii_lowercase();
            let tint = if fs.contains("ntfs") || fs.contains("refs") {
                Color32::from_rgb(58, 143, 226)
            } else if fs.contains("fat") || fs.contains("swap") {
                Color32::from_rgb(223, 157, 59)
            } else if fs.contains("ext") || fs.contains("btrfs") || fs.contains("xfs") {
                Color32::from_rgb(36, 174, 135)
            } else if fs.contains("apfs") || fs.contains("hfs") {
                Color32::from_rgb(171, 120, 236)
            } else {
                // New GPT partitions have no filesystem. Keep their swatches
                // distinct and stable when boundaries move.
                let colors = [
                    palette.accent,
                    Color32::from_rgb(140, 132, 243),
                    Color32::from_rgb(37, 183, 142),
                ];
                let index = id.bytes().map(usize::from).sum::<usize>() % colors.len();
                colors[index]
            };
            palette
                .panel
                .lerp_to_gamma(tint, if palette.light { 0.32 } else { 0.40 })
        }
    }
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
                .exact_size(224.0)
                .show_separator_line(false)
                .frame(
                    Frame::new()
                        .fill(palette.bg)
                        .inner_margin(Margin::symmetric(13, 16)),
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
                egui::ScrollArea::vertical()
                    .id_salt("diskwiz-workspace")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.show_workspace(ui, enabled);
                    });
            });
    }

    fn show_header(&mut self, root: &mut Ui, enabled: bool) {
        let ctx = root.ctx().clone();
        wiz_ui::Header::new(PRODUCT)
            .window()
            .show_inside(root, |bar| {
                bar.leading(|ui| {
                    if ui
                        .add_enabled(enabled, Button::primary(Icon::Plus, "New image"))
                        .clicked()
                    {
                        self.open_dialog(Dialog::image(self.settings.default_image_mib));
                    }
                    if ui
                        .add_enabled(enabled, Button::quiet(Icon::Refresh, "Refresh drives"))
                        .clicked()
                    {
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
        heading(ui, "Drives", 19.0);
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
                        .filter(|drive| drive.plan.is_image() == image)
                        .peekable();
                    if entries.peek().is_none() {
                        continue;
                    }
                    muted(ui, heading);
                    for drive in entries {
                        let active = Some(&drive.key) == self.workspace.current.as_ref();
                        let disk = drive.plan.disk();
                        let mut text = if image {
                            bytes(disk.size_bytes)
                        } else {
                            format!("{} · {}", bytes(disk.size_bytes), disk.id)
                        };
                        let pending = drive.plan.operations().len();
                        if pending > 0 {
                            text.push_str(&format!(" · {pending} queued"));
                        }
                        let label = drive.label();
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
                        if ui.add_enabled(enabled, row).clicked() && !active {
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
            let width = ui.available_width().min(330.0);
            let drives: Vec<(Option<String>, String)> = self
                .workspace
                .drives
                .iter()
                .map(|drive| {
                    let disk = drive.plan.disk();
                    let label = if drive.plan.is_image() {
                        format!("{} · {}", drive.label(), bytes(disk.size_bytes))
                    } else {
                        format!(
                            "{} · {} · {}",
                            drive.label(),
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
                }
            });
            self.show_warnings(ui);
        });
    }

    fn show_warnings(&self, ui: &mut Ui) {
        if self.workspace.warnings.is_empty() {
            return;
        }
        let label = format!("Inventory notes ({})", self.workspace.warnings.len());
        wiz_ui::button::menu(ui, Button::quiet(Icon::Info, &label), |ui| {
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
        egui::Panel::bottom("diskwiz-footer")
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(palette.panel)
                    .inner_margin(Margin::symmetric(14, 9))
                    .stroke(Stroke::new(1.0_f32, palette.line)),
            )
            .show_inside(root, |ui| {
                let wide = ui.available_width() >= 850.0;
                if wide {
                    ui.horizontal(|ui| {
                        let show_image = self
                            .workspace
                            .current()
                            .is_some_and(|drive| drive.plan.is_image());
                        let reserved = if show_image { 460.0 } else { 480.0 };
                        let width = (ui.available_width() - reserved).max(0.0);
                        ui.allocate_ui_with_layout(
                            vec2(width, 32.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                self.show_notice(ui);
                            },
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            self.show_plan_actions(ui, enabled, true)
                        });
                    });
                } else {
                    ui.horizontal_wrapped(|ui| self.show_plan_actions(ui, enabled, false));
                    ui.add_space(3.0);
                    ui.horizontal(|ui| self.show_notice(ui));
                }
            });
    }

    fn show_notice(&self, ui: &mut Ui) {
        let palette = wiz_ui::palette(ui.ctx());
        let pending = self
            .workspace
            .current()
            .map_or(0, |drive| drive.plan.operations().len());
        if pending > 0 {
            let changes = if pending == 1 { "change" } else { "changes" };
            ui.label(RichText::new(format!("{pending} queued {changes}")).color(palette.accent));
            ui.separator();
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
        } else if let Some(drive) = self.workspace.current()
            && let Some(last) = drive.plan.operations().last()
        {
            let latest = format!("Last change · {}", operation_label(drive, last));
            ui.add(egui::Label::new(RichText::new(&latest).color(palette.muted)).truncate())
                .on_hover_text(latest);
        } else if self
            .workspace
            .current()
            .is_some_and(|drive| drive.plan.is_image())
        {
            muted(ui, "GPT image draft");
        } else {
            muted(ui, "Physical drive inventory · Read-only access");
        }
    }

    fn show_plan_actions(&mut self, ui: &mut Ui, enabled: bool, reversed: bool) {
        let drive = self.workspace.current();
        let pending = drive.map_or(0, |drive| drive.plan.operations().len());
        let image = drive.is_some_and(|drive| drive.plan.is_image());
        let physical = drive.is_some_and(|drive| !drive.plan.is_image());
        let export = drive.is_some_and(|drive| !drive.stale());
        let actions = if reversed { [2, 1, 0] } else { [0, 1, 2] };
        for action in actions {
            match action {
                0 if ui
                    .add_enabled(enabled && pending > 0, Button::quiet(Icon::Back, "Undo"))
                    .on_hover_text("Undo the last queued change (Ctrl/⌘ + Z)")
                    .clicked() =>
                {
                    self.workspace.undo()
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
                "Choose a physical drive or create a blank GPT image plan.",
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
        let (icon, kind, hint) = if drive.plan.is_image() {
            (
                Icon::File,
                "Image draft",
                "Write a new image file to save this layout.",
            )
        } else {
            (
                Icon::Lock,
                "Physical drive · Read-only",
                "Changes affect the plan only. DiskWiz never writes to the physical drive.",
            )
        };
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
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
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let title = drive.label();
                    ui.add(
                        egui::Label::new(wiz_ui::fonts::heading(ui.ctx(), &title).size(26.0))
                            .truncate(),
                    )
                    .on_hover_text(title);
                });
            })
        });
        let id = if drive.plan.is_image() {
            String::new()
        } else {
            format!("{} · ", disk.id)
        };
        let geometry = format!(
            "{id}{} · {} · {} bytes per sector",
            bytes(disk.size_bytes),
            disk.table,
            disk.logical_sector_size
        );
        ui.add(egui::Label::new(RichText::new(&geometry).color(palette.muted)).truncate())
            .on_hover_text(geometry);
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
        } else if disk.read_only {
            let _ = Notice::warning("Planning is disabled for this drive.").show(ui);
        } else if disk.table == PartitionTable::Unknown {
            let _ = Notice::warning(
                "The partition table is unavailable. Planning requires GPT or MBR geometry.",
            )
            .show(ui);
        }
        ui.add_space(5.0);
        let layout = regions(&drive.plan);
        let mut selected = drive.selected.clone();
        let mut dialog = None;
        card(ui, None, |ui| {
            text_row(ui, 23.0, |ui| {
                heading(ui, "Partition map", 18.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let summary = if crate::plan::is_whole_device_volume(disk) {
                        "Whole-device volume".to_owned()
                    } else if drive.plan.usable_extent().is_some() {
                        let free = layout
                            .iter()
                            .filter(|r| matches!(r.selection, Selection::Free(_)))
                            .map(|r| r.size)
                            .sum();
                        format!("{} unallocated", bytes(free))
                    } else {
                        "Unallocated space unknown".to_owned()
                    };
                    muted(ui, summary);
                    if ui.available_width() > 154.0 {
                        ui.separator();
                        let count = disk.partitions.len();
                        muted(
                            ui,
                            if count == 1 {
                                "1 partition".to_owned()
                            } else {
                                format!("{count} partitions")
                            },
                        );
                    }
                });
            });
            disk_map(
                ui,
                disk.size_bytes,
                &layout,
                &mut selected,
                enabled,
                self.settings.show_map_labels,
            );
            ui.add_space(4.0);
            let editable = enabled && drive.editable();
            partition_actions(ui, &layout, selected.as_ref(), editable, &mut dialog);
        });
        ui.add_space(6.0);
        if ui.available_width() >= 725.0 {
            ui.horizontal_top(|ui| {
                let width = ui.available_width();
                let inspector_width = 264.0;
                let table_width = (width - inspector_width - ui.spacing().item_spacing.x).max(0.0);
                ui.allocate_ui_with_layout(
                    vec2(table_width, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        show_table(ui, &layout, &mut selected, enabled);
                    },
                );
                ui.allocate_ui_with_layout(
                    vec2(inspector_width, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        show_inspector(ui, drive, &layout, selected.as_ref());
                    },
                );
            });
        } else {
            show_table(ui, &layout, &mut selected, enabled);
            ui.add_space(6.0);
            show_inspector(ui, drive, &layout, selected.as_ref());
        }
        ui.add_space(6.0);
        show_queue(ui, drive);
        if let Some(drive) = self.workspace.current_mut() {
            drive.selected = selected;
        }
        if let Some(dialog) = dialog {
            self.open_dialog(dialog);
        }
    }
}

fn disk_map(
    ui: &mut Ui,
    total: u64,
    regions: &[Region<'_>],
    selected: &mut Option<Selection>,
    enabled: bool,
    labels: bool,
) {
    let palette = wiz_ui::palette(ui.ctx());
    let height = if ui.ctx().content_rect().height() < 560.0 {
        80.0
    } else {
        88.0
    };
    let (map, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    ui.painter().rect_filled(map, 6, palette.surface);
    if total == 0 {
        return;
    }
    let track = map.shrink(4.0);
    let x = |byte: u64| {
        track.left() + track.width() * (byte as f64 / total as f64).clamp(0.0, 1.0) as f32
    };
    for region in regions {
        let rect = Rect::from_min_max(
            pos2(x(region.start), track.top()),
            pos2(x(region.start.saturating_add(region.size)), track.bottom()),
        );
        if rect.width() <= 0.0 {
            continue;
        }
        let active = selected.as_ref() == Some(&region.selection);
        let response = ui.interact(
            rect,
            ui.id().with(("segment", region.start)),
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::SelectableLabel,
                enabled,
                active,
                region.label(),
            )
        });
        if response.clicked() {
            *selected = Some(region.selection.clone());
        }
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        let mut fill = region_color(region, &palette);
        if response.hovered() {
            fill = fill.lerp_to_gamma(palette.strong(), 0.06);
        }
        painter.rect_filled(rect, 1, fill);
        if matches!(region.selection, Selection::Free(_)) {
            let mut line = rect.left() - rect.height();
            while line < rect.right() {
                painter.line_segment(
                    [
                        pos2(line, rect.bottom()),
                        pos2(line + rect.height(), rect.top()),
                    ],
                    Stroke::new(1.0_f32, fill.lerp_to_gamma(palette.muted, 0.18)),
                );
                line += 10.0;
            }
        }
        painter.vline(
            rect.left(),
            rect.y_range(),
            Stroke::new(1.0_f32, palette.bg),
        );
        if active || response.has_focus() {
            painter.rect_stroke(
                rect,
                2,
                Stroke::new(2.0_f32, palette.accent),
                egui::StrokeKind::Inside,
            );
            if active && rect.width() >= 26.0 {
                let center = rect.center_top() + vec2(0.0, 4.0);
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        center - vec2(6.0, 2.0),
                        center + vec2(6.0, -2.0),
                        center + vec2(0.0, 4.0),
                    ],
                    palette.accent,
                    Stroke::NONE,
                ));
            }
        }
        if labels && rect.width() >= 64.0 {
            let size = bytes(region.size);
            let detail = format!("{size} · {:.1}%", 100.0 * region.size as f64 / total as f64);
            let font = egui::TextStyle::Small.resolve(ui.style());
            let detail = painter.layout_no_wrap(detail, font.clone(), palette.text);
            let detail = if detail.size().x <= rect.width() - 12.0 {
                detail
            } else {
                painter.layout_no_wrap(size, font, palette.text)
            };
            let mut job = egui::text::LayoutJob::simple_singleline(
                region.label().to_owned(),
                wiz_ui::fonts::font(ui.ctx(), 14.0, wiz_ui::fonts::LABEL),
                palette.text,
            );
            job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 12.0);
            let title = painter.layout_job(job);
            let offset = if detail.size().x <= rect.width() - 8.0 {
                painter.galley(
                    rect.center() + vec2(-detail.size().x * 0.5, 3.0),
                    detail,
                    palette.text,
                );
                -10.0
            } else {
                0.0
            };
            painter.galley(
                rect.center() + vec2(-title.size().x * 0.5, offset - title.size().y * 0.5),
                title,
                palette.text,
            );
        }
        response.on_hover_text(format!(
            "{} · {}\nStarts at byte {}\n{} bytes",
            region.label(),
            bytes(region.size),
            region.start,
            region.size
        ));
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

fn show_table(
    ui: &mut Ui,
    regions: &[Region<'_>],
    selected: &mut Option<Selection>,
    enabled: bool,
) {
    let palette = wiz_ui::palette(ui.ctx());
    card(ui, Some("Partitions"), |ui| {
        // The entire row is a target, including regions narrower than a pixel on the map.
        ui.spacing_mut().item_spacing.y = 2.0;
        let width = ui.available_width();
        let size_width = (width * 0.18).clamp(83.0, 130.0);
        let fs_width = (width * 0.20).clamp(86.0, 142.0);
        let name_width = width - 2.0 * size_width - fs_width;
        let (header, _) = ui.allocate_exact_size(vec2(width, 24.0), Sense::hover());
        let left = header.left();
        let columns = [
            (left + 28.0, name_width - 36.0, Align::Min),
            (left + name_width, fs_width - 8.0, Align::Min),
            (
                header.right() - size_width - 10.0,
                size_width - 8.0,
                Align::Max,
            ),
            (header.right() - 10.0, size_width - 8.0, Align::Max),
        ];
        for ((x, _, align), label) in columns
            .iter()
            .zip(["Region", "Filesystem", "Size", "Start"])
        {
            ui.painter().text(
                pos2(*x, header.center().y),
                Align2([*align, Align::Center]),
                label,
                egui::TextStyle::Small.resolve(ui.style()),
                palette.muted,
            );
        }
        ui.painter().hline(
            header.x_range(),
            header.bottom(),
            Stroke::new(1.0_f32, palette.line),
        );
        for region in regions {
            let (row, response) = ui.allocate_exact_size(
                vec2(width, 30.0),
                if enabled {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            if response.clicked() {
                *selected = Some(region.selection.clone());
            }
            let active = Some(&region.selection) == selected.as_ref();
            let fs = region
                .partition
                .and_then(|part| part.filesystem.as_deref())
                .unwrap_or("—");
            let size = bytes(region.size);
            let start = bytes(region.start);
            let label = format!("{} · {fs} · {size} at {start}", region.label());
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::SelectableLabel,
                    enabled,
                    active,
                    &label,
                )
            });
            let painter = ui.painter();
            if active {
                painter.rect_filled(row, 5, palette.panel.lerp_to_gamma(palette.accent, 0.16));
                painter.vline(
                    row.left() + 1.5,
                    row.shrink(5.0).y_range(),
                    Stroke::new(3.0_f32, palette.accent),
                );
            } else if enabled && response.hovered() {
                painter.rect_filled(row, 5, palette.hover);
            }
            if response.has_focus() {
                painter.rect_stroke(
                    row,
                    5,
                    Stroke::new(1.0_f32, palette.accent),
                    egui::StrokeKind::Inside,
                );
            }
            let chip = Rect::from_center_size(pos2(left + 15.0, row.center().y), vec2(11.0, 11.0));
            let color = region_color(region, &palette);
            painter.rect_filled(chip, 2, color);
            painter.rect_stroke(
                chip,
                2,
                Stroke::new(1.0_f32, color.lerp_to_gamma(palette.muted, 0.45)),
                egui::StrokeKind::Inside,
            );
            for (index, ((x, room, align), value)) in columns
                .iter()
                .zip([region.label(), fs, &size, &start])
                .enumerate()
            {
                let font = if index == 0 {
                    wiz_ui::fonts::LABEL
                } else {
                    wiz_ui::fonts::REGULAR
                };
                let color = if index == 0 && active {
                    palette.accent
                } else if index == 3 || value == "—" {
                    palette.muted
                } else {
                    palette.text
                };
                let mut job = egui::text::LayoutJob::simple_singleline(
                    value.to_owned(),
                    wiz_ui::fonts::font(ui.ctx(), 14.0, font),
                    color,
                );
                job.wrap = egui::text::TextWrapping::truncate_at_width(*room);
                let text = painter.layout_job(job);
                let position = Align2([*align, Align::Center])
                    .anchor_size(pos2(*x, row.center().y), text.size());
                painter.galley(position.min, text, color);
            }
            response.on_hover_text(label);
        }
    });
}

fn detail(ui: &mut Ui, key: &str, value: &str) {
    text_row(ui, 25.0, |ui| {
        muted(ui, key);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add(egui::Label::new(value).truncate())
                .on_hover_text(value);
        });
    });
}

fn show_inspector(
    ui: &mut Ui,
    drive: &Drive,
    regions: &[Region<'_>],
    selected: Option<&Selection>,
) {
    let palette = wiz_ui::palette(ui.ctx());
    card(ui, Some("Region details"), |ui| {
        let Some(region) = regions
            .iter()
            .find(|region| Some(&region.selection) == selected)
        else {
            muted(ui, "Select a partition or an unallocated region.");
            return;
        };
        ui.horizontal(|ui| {
            let (chip, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
            ui.painter()
                .rect_filled(chip, 2, region_color(region, &palette));
            ui.add(
                egui::Label::new(wiz_ui::fonts::heading(ui.ctx(), region.label()).size(16.0))
                    .truncate(),
            )
            .on_hover_text(region.label());
        });
        let sector = u64::from(drive.plan.disk().logical_sector_size).max(1);
        detail(ui, "Size", &bytes(region.size));
        detail(ui, "Start sector", &(region.start / sector).to_string());
        detail(ui, "Sectors", &(region.size / sector).to_string());
        if let Some(partition) = region.partition {
            detail(ui, "Partition ID", &partition.id);
            if let Some(fs) = &partition.filesystem {
                detail(ui, "Filesystem", fs);
            }
            if partition.protected {
                ui.colored_label(palette.warning, "Protected partition");
            }
            for mount in &partition.mount_points {
                detail(ui, "Mounted at", mount);
            }
        } else if matches!(region.selection, Selection::Reserved(_)) {
            muted(ui, "Unavailable for partition planning.");
        }
    });
}

fn show_queue(ui: &mut Ui, drive: &Drive) {
    let operations = drive.plan.operations();
    let title = format!("Queued changes ({})", operations.len());
    card(ui, None, |ui| {
        text_row(ui, 23.0, |ui| {
            heading(ui, &title, 18.0);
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
        if operations.is_empty() {
            muted(
                ui,
                if drive.editable() {
                    "Select a region to plan a partition change."
                } else {
                    "No changes planned."
                },
            );
        }
        ui.spacing_mut().item_spacing.y = 3.0;
        for (index, operation) in operations.iter().enumerate() {
            text_row(ui, 18.0, |ui| {
                muted(ui, format!("{:02}", index + 1));
                let label = operation_label(drive, operation);
                ui.add(egui::Label::new(label.as_str()).truncate())
                    .on_hover_text(label);
            });
        }
    });
}
