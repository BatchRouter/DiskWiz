use diskwiz::{Operation, Partition, PartitionTable, Plan};
use eframe::egui::{
    self, Align, Align2, Color32, Frame, Layout, Margin, Rect, RichText, Sense, Stroke, Ui, pos2,
    vec2,
};
use wiz_ui::{Button, Icon};

use super::dialogs::Dialog;
use super::{Desktop, Drive, PRODUCT};

const WARNING: Color32 = Color32::from_rgb(248, 194, 117);
const ERROR: Color32 = Color32::from_rgb(255, 164, 169);
const FREE: Color32 = Color32::from_rgb(46, 61, 72);
const RESERVED: Color32 = Color32::from_rgb(69, 73, 91);
const BLUE: Color32 = Color32::from_rgb(48, 96, 142);
const GREEN: Color32 = Color32::from_rgb(43, 107, 100);
const AMBER: Color32 = Color32::from_rgb(118, 91, 52);
const VIOLET: Color32 = Color32::from_rgb(92, 75, 141);
const RAW: Color32 = Color32::from_rgb(75, 92, 130);

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Selection {
    Partition(String),
    Free(u64),
    Reserved(u64),
}

pub(super) struct Region<'a> {
    pub(super) selection: Selection,
    start: u64,
    size: u64,
    partition: Option<&'a Partition>,
    mapped: bool,
}

pub(super) fn regions(plan: &Plan) -> Vec<Region<'_>> {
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
    fn label(&self) -> &str {
        match (&self.selection, self.partition) {
            (Selection::Free(_), _) => "Unallocated",
            (Selection::Reserved(_), _) if self.mapped => "Reserved",
            (Selection::Reserved(_), _) => "Unmapped",
            (_, Some(partition)) if !partition.name.trim().is_empty() => &partition.name,
            (_, Some(partition)) => &partition.id,
            _ => "Partition",
        }
    }

    fn color(&self) -> Color32 {
        match &self.selection {
            Selection::Free(_) => FREE,
            Selection::Reserved(_) => RESERVED,
            Selection::Partition(_) => {
                let fs = self
                    .partition
                    .and_then(|partition| partition.filesystem.as_deref())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if fs.contains("ntfs") || fs.contains("refs") {
                    BLUE
                } else if fs.contains("fat") || fs.contains("swap") {
                    AMBER
                } else if fs.contains("ext") || fs.contains("btrfs") || fs.contains("xfs") {
                    GREEN
                } else if fs.contains("apfs") || fs.contains("hfs") {
                    VIOLET
                } else {
                    RAW
                }
            }
        }
    }
}

pub(super) fn bytes(size: u64) -> String {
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

fn card(ui: &Ui) -> Frame {
    let palette = wiz_ui::palette(ui.ctx());
    Frame::new()
        .fill(palette.panel)
        .stroke(Stroke::new(1.0_f32, palette.line))
        .corner_radius(10)
        .inner_margin(Margin::same(13))
}

fn heading(ui: &mut Ui, title: &str, size: f32) {
    ui.label(wiz_ui::fonts::heading(ui.ctx(), title).size(size));
}

fn muted(ui: &mut Ui, label: impl Into<String>) {
    let palette = wiz_ui::palette(ui.ctx());
    ui.label(RichText::new(label.into()).color(palette.muted));
}

impl Desktop {
    pub(super) fn show(&mut self, root: &mut Ui) {
        let palette = wiz_ui::palette(root.ctx());
        let enabled = self.job.is_none() && self.settings.window.is_none() && self.dialog.is_none();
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
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(palette.bg)
                    .inner_margin(Margin::symmetric(14, 14)),
            )
            .show_inside(root, |ui| {
                if !wide {
                    self.show_chooser(ui, enabled);
                    ui.add_space(8.0);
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
        wiz_ui::Header::new(PRODUCT).show_inside(root, |bar| {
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
                if ui
                    .add_enabled(enabled, Button::quiet(Icon::Settings, "Settings"))
                    .on_hover_text("Open Settings with Ctrl/⌘ + comma")
                    .clicked()
                {
                    self.settings.open();
                }
            });
        });
    }

    fn show_drives(&mut self, ui: &mut Ui, enabled: bool) {
        let palette = wiz_ui::palette(ui.ctx());
        heading(ui, "Drives", 19.0);
        ui.add_space(7.0);
        egui::ScrollArea::vertical()
            .id_salt("diskwiz-inventory")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (image, heading) in [(false, "Physical drives"), (true, "Disk images")] {
                    let mut entries = self
                        .drives
                        .iter()
                        .filter(|drive| drive.plan.is_image() == image)
                        .peekable();
                    if entries.peek().is_none() {
                        continue;
                    }
                    muted(ui, heading);
                    for drive in entries {
                        let active = Some(&drive.key) == self.current.as_ref();
                        let text = if image {
                            bytes(drive.plan.disk().size_bytes)
                        } else {
                            format!(
                                "{} · {}",
                                bytes(drive.plan.disk().size_bytes),
                                drive.plan.disk().id
                            )
                        };
                        let label = drive.label();
                        let available = ui.available_width();
                        let response = ui.add_enabled(
                            enabled,
                            egui::Button::new(label.as_str())
                                .selected(active)
                                .truncate()
                                .min_size(vec2(available, 32.0)),
                        );
                        if response.on_hover_text(&label).clicked() {
                            self.current = Some(drive.key.clone());
                        }
                        ui.add(
                            egui::Label::new(RichText::new(&text).small().color(palette.muted))
                                .truncate(),
                        )
                        .on_hover_text(text);
                        ui.add_space(4.0);
                    }
                    ui.add_space(8.0);
                }
                if self.drives.is_empty() {
                    muted(
                        ui,
                        if self.job.is_some() {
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
            let Some(drive) = self.current() else {
                self.show_warnings(ui);
                return;
            };
            let title = format!(
                "{} · {}",
                drive.label(),
                bytes(drive.plan.disk().size_bytes)
            );
            ui.add_enabled_ui(enabled, |ui| {
                egui::ComboBox::from_id_salt("diskwiz-drive-chooser")
                    .selected_text(title)
                    .width(ui.available_width().min(330.0))
                    .truncate()
                    .show_ui(ui, |ui| {
                        for drive in &self.drives {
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
                            ui.selectable_value(&mut self.current, Some(drive.key.clone()), label);
                        }
                    });
            });
            self.show_warnings(ui);
        });
    }

    fn show_warnings(&self, ui: &mut Ui) {
        if self.warnings.is_empty() {
            return;
        }
        let label = format!("Inventory notes ({})", self.warnings.len());
        wiz_ui::button::menu(ui, Button::quiet(Icon::Info, &label), |ui| {
            egui::ScrollArea::vertical()
                .max_height(280.0)
                .show(ui, |ui| {
                    ui.set_max_width(360.0);
                    for warning in &self.warnings {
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
                        let show_image = self.current().is_some_and(|drive| drive.plan.is_image());
                        let reserved = if show_image { 460.0 } else { 295.0 };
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
            .current()
            .map_or(0, |drive| drive.plan.operations().len());
        if pending > 0 {
            let changes = if pending == 1 { "change" } else { "changes" };
            ui.label(RichText::new(format!("{pending} queued {changes}")).color(palette.accent));
            ui.separator();
        }
        if let Some(job) = &self.job {
            ui.spinner();
            ui.label(job.label);
        } else if let Some(notice) = &self.notice {
            ui.add(
                egui::Label::new(RichText::new(&notice.message).color(if notice.error {
                    ERROR
                } else {
                    palette.accent
                }))
                .truncate(),
            )
            .on_hover_text(&notice.message);
        } else if self.current().is_some_and(|drive| drive.plan.is_image()) {
            muted(ui, "GPT image draft");
        } else {
            muted(ui, "Physical drive inventory · Read-only access");
        }
    }

    fn show_plan_actions(&mut self, ui: &mut Ui, enabled: bool, reversed: bool) {
        let drive = self.current();
        let pending = drive.map_or(0, |drive| drive.plan.operations().len());
        let image = drive.is_some_and(|drive| drive.plan.is_image());
        let export = drive.is_some_and(|drive| !drive.stale());
        let actions = if reversed { [2, 1, 0] } else { [0, 1, 2] };
        for action in actions {
            match action {
                0 if ui
                    .add_enabled(enabled && pending > 0, Button::quiet(Icon::Back, "Undo"))
                    .on_hover_text("Undo the last queued change (Ctrl/⌘ + Z)")
                    .clicked() =>
                {
                    self.undo()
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
                _ => {}
            }
        }
    }

    fn show_workspace(&mut self, ui: &mut Ui, enabled: bool) {
        let Some(drive) = self.current() else {
            card(ui).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                heading(
                    ui,
                    if self.job.is_some() {
                        "Reading drives"
                    } else {
                        "No drive selected"
                    },
                    24.0,
                );
                muted(
                    ui,
                    "Choose a physical drive or create a blank GPT image plan.",
                );
                ui.add_space(6.0);
                if ui
                    .add_enabled(enabled, Button::secondary(Icon::Plus, "New disk image"))
                    .clicked()
                {
                    self.open_dialog(Dialog::image(self.settings.default_image_mib));
                }
            });
            return;
        };
        let disk = drive.plan.disk();
        let title = drive.label();
        ui.add(egui::Label::new(wiz_ui::fonts::heading(ui.ctx(), &title).size(27.0)).truncate())
            .on_hover_text(title);
        let kind = if drive.plan.is_image() {
            "Image draft"
        } else {
            "Physical drive · Plan only"
        };
        let id = if drive.plan.is_image() {
            String::new()
        } else {
            format!("{} · ", disk.id)
        };
        muted(
            ui,
            format!(
                "{id}{} · {} · {} bytes per sector · {kind}",
                bytes(disk.size_bytes),
                disk.table,
                disk.logical_sector_size
            ),
        );
        if drive.disconnected {
            ui.colored_label(
                WARNING,
                "The drive is disconnected. Undo queued changes to remove this plan.",
            );
        } else if drive.stale() {
            ui.colored_label(
                WARNING,
                "The drive layout changed. Undo queued changes to load the latest layout.",
            );
        } else if disk.read_only {
            ui.colored_label(WARNING, "This drive reports write protection.");
        } else if disk.table == PartitionTable::Unknown {
            ui.colored_label(
                WARNING,
                "The partition table is unavailable. Planning requires GPT or MBR geometry.",
            );
        }
        ui.add_space(9.0);
        let layout = regions(&drive.plan);
        let mut selected = drive.selected.clone();
        let mut dialog = None;
        card(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            heading(ui, "Partition map", 18.0);
            ui.add_space(5.0);
            disk_map(
                ui,
                disk.size_bytes,
                &layout,
                &mut selected,
                enabled,
                self.settings.show_map_labels,
            );
            ui.add_space(8.0);
            let editable = enabled
                && !drive.stale()
                && !disk.read_only
                && disk.table != PartitionTable::Unknown;
            partition_actions(ui, &layout, selected.as_ref(), editable, &mut dialog);
        });
        ui.add_space(10.0);
        if ui.available_width() >= 725.0 {
            ui.horizontal_top(|ui| {
                let width = ui.available_width();
                let inspector_width = 250.0;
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
            ui.add_space(10.0);
            show_inspector(ui, drive, &layout, selected.as_ref());
        }
        ui.add_space(10.0);
        show_queue(ui, drive);
        if let Some(drive) = self.current_mut() {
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
    let (map, _) = ui.allocate_exact_size(vec2(ui.available_width(), 88.0), Sense::hover());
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
        let painter = ui.painter().with_clip_rect(rect);
        let fill = if response.hovered() {
            region.color().lerp_to_gamma(Color32::WHITE, 0.10)
        } else {
            region.color()
        };
        painter.rect_filled(rect, 1, fill);
        if matches!(region.selection, Selection::Free(_)) {
            let mut line = rect.left() - rect.height();
            while line < rect.right() {
                painter.line_segment(
                    [
                        pos2(line, rect.bottom()),
                        pos2(line + rect.height(), rect.top()),
                    ],
                    Stroke::new(1.0_f32, palette.line),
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
        }
        if labels && rect.width() >= 72.0 {
            let label_font = wiz_ui::fonts::font(ui.ctx(), 13.0, wiz_ui::fonts::LABEL);
            let text = painter.layout_no_wrap(region.label().to_owned(), label_font, palette.text);
            if text.size().x + 12.0 <= rect.width() {
                painter.galley(
                    rect.center() - vec2(text.size().x * 0.5, 16.0),
                    text,
                    palette.text,
                );
            }
            painter.text(
                rect.center() + vec2(0.0, 13.0),
                Align2::CENTER_CENTER,
                bytes(region.size),
                egui::TextStyle::Small.resolve(ui.style()),
                palette.text,
            );
        }
        response.on_hover_text(format!(
            "{} · {}\nStarts at byte {}",
            region.label(),
            bytes(region.size),
            region.start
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
    let partition = region
        .and_then(|region| region.partition)
        .filter(|partition| !partition.protected && partition.mount_points.is_empty());
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(
                enabled && free.is_some(),
                Button::secondary(Icon::Plus, "New partition"),
            )
            .clicked()
            && let Some(free) = free
        {
            *dialog = Some(Dialog::create(free.start, free.size));
        }
        if ui
            .add_enabled(
                enabled && partition.is_some(),
                Button::quiet(Icon::Edit, "Resize boundary"),
            )
            .clicked()
            && let Some(partition) = partition
        {
            let end = partition.start_bytes.saturating_add(partition.size_bytes);
            let extra = regions
                .iter()
                .find(|region| region.selection == Selection::Free(end))
                .map_or(0, |region| region.size);
            *dialog = Some(Dialog::resize(
                partition.id.clone(),
                display_name(partition).to_owned(),
                partition.size_bytes,
                partition.size_bytes.saturating_add(extra),
            ));
        }
        if ui
            .add_enabled(
                enabled && partition.is_some(),
                Button::quiet(Icon::Trash, "Delete"),
            )
            .clicked()
            && let Some(partition) = partition
        {
            *dialog = Some(Dialog::Delete {
                id: partition.id.clone(),
                name: display_name(partition).to_owned(),
                size: partition.size_bytes,
            });
        }
        if let Some(region) = region {
            ui.add(
                egui::Label::new(
                    RichText::new(format!("{} selected", region.label()))
                        .small()
                        .color(palette.muted),
                )
                .truncate(),
            );
        }
    });
}

fn display_name(partition: &Partition) -> &str {
    if partition.name.trim().is_empty() {
        &partition.id
    } else {
        &partition.name
    }
}

fn show_table(
    ui: &mut Ui,
    regions: &[Region<'_>],
    selected: &mut Option<Selection>,
    enabled: bool,
) {
    let palette = wiz_ui::palette(ui.ctx());
    card(ui).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        heading(ui, "Partitions", 18.0);
        ui.add_space(4.0);
        let spacing = ui.spacing().item_spacing;
        let name_width = (ui.available_width() - 208.0 - 3.0 * spacing.x).max(85.0);
        egui::Grid::new("diskwiz-partition-table")
            .num_columns(4)
            .spacing(spacing)
            .min_row_height(27.0)
            .striped(true)
            .show(ui, |ui| {
                for name in ["Region", "Filesystem", "Size", "Start"] {
                    ui.label(RichText::new(name).small().color(palette.muted));
                }
                ui.end_row();
                for region in regions {
                    let is_selected = Some(&region.selection) == selected.as_ref();
                    ui.allocate_ui_with_layout(
                        vec2(name_width, 28.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            let (chip, _) =
                                ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                            ui.painter().rect_filled(
                                chip,
                                2,
                                region.color().lerp_to_gamma(Color32::WHITE, 0.2),
                            );
                            let label = region.label();
                            if ui
                                .add_enabled(
                                    enabled,
                                    egui::Button::new(label).selected(is_selected).truncate(),
                                )
                                .on_hover_text(label)
                                .clicked()
                            {
                                *selected = Some(region.selection.clone());
                            }
                        },
                    );
                    ui.add_sized(
                        [72.0, 26.0],
                        egui::Label::new(
                            region
                                .partition
                                .and_then(|part| part.filesystem.as_deref())
                                .unwrap_or("—"),
                        )
                        .truncate(),
                    );
                    ui.add_sized(
                        [67.0, 26.0],
                        egui::Label::new(bytes(region.size)).truncate(),
                    );
                    ui.add_sized(
                        [69.0, 26.0],
                        egui::Label::new(bytes(region.start)).truncate(),
                    );
                    ui.end_row();
                }
            });
    });
}

fn show_inspector(
    ui: &mut Ui,
    drive: &Drive,
    regions: &[Region<'_>],
    selected: Option<&Selection>,
) {
    card(ui).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        heading(ui, "Region details", 18.0);
        ui.add_space(5.0);
        let Some(region) = regions
            .iter()
            .find(|region| Some(&region.selection) == selected)
        else {
            muted(ui, "Select a partition or an unallocated region.");
            return;
        };
        ui.add(
            egui::Label::new(wiz_ui::fonts::heading(ui.ctx(), region.label()).size(15.0))
                .truncate(),
        )
        .on_hover_text(region.label());
        let sector = u64::from(drive.plan.disk().logical_sector_size).max(1);
        muted(
            ui,
            format!("{} · {} sectors", bytes(region.size), region.size / sector),
        );
        muted(ui, format!("Start at sector {}", region.start / sector));
        if let Some(partition) = region.partition {
            if !partition.mount_points.is_empty() {
                ui.add_space(5.0);
                muted(ui, "Mount points");
                for mount in &partition.mount_points {
                    ui.add(egui::Label::new(mount).truncate())
                        .on_hover_text(mount);
                }
            }
            if partition.protected {
                ui.colored_label(WARNING, "Protected partition");
            }
        }
    });
}

fn show_queue(ui: &mut Ui, drive: &Drive) {
    card(ui).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        let operations = drive.plan.operations();
        heading(ui, &format!("Queued changes ({})", operations.len()), 18.0);
        if operations.is_empty() {
            muted(ui, "Select a region to plan a partition change.");
        }
        for operation in operations {
            let label = match operation {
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
            };
            ui.add(egui::Label::new(label.as_str()).truncate())
                .on_hover_text(label);
        }
    });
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
