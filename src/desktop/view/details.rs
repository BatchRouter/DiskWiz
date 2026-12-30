use super::map::region_color;
use super::*;

fn region_state(drive: &Drive, region: &Region<'_>) -> &'static str {
    let Some(partition) = region.partition else {
        return if matches!(region.selection, Selection::Free(_)) {
            "Free"
        } else {
            "—"
        };
    };
    if drive.is_inspected() {
        "Read-only"
    } else if partition.protected {
        "Protected"
    } else if !partition.mount_points.is_empty() {
        "Mounted"
    } else if drive.plan.disk().read_only {
        "Read-only"
    } else if let Some(old) = drive
        .plan
        .original()
        .partitions
        .iter()
        .find(|old| old.id == partition.id)
    {
        if old.size_bytes == partition.size_bytes {
            "—"
        } else {
            "Resized"
        }
    } else {
        "New"
    }
}

pub(super) fn blocker<'a, 'p>(
    regions: &'a [Region<'p>],
    selected: Option<&Selection>,
) -> Option<&'a Region<'p>> {
    let i = regions
        .iter()
        .position(|region| region.partition.is_some() && Some(&region.selection) == selected)?;
    regions
        .get(i + 1)
        .filter(|next| !matches!(next.selection, Selection::Free(_)))
}

pub(super) fn show_table(
    ui: &mut Ui,
    drive: &Drive,
    regions: &[Region<'_>],
    actions: &mut RegionActions,
) {
    let enabled = actions.enabled;
    let palette = wiz_ui::palette(ui.ctx());
    surface(ui, |ui| {
        text_row(ui, 22.0, |ui| {
            heading(ui, "Partitions", 17.0);
            let count = drive.plan.disk().partitions.len();
            muted(ui, format!("{count}"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                muted(
                    ui,
                    if drive.plan.operations().is_empty() {
                        "Current layout"
                    } else {
                        "After changes"
                    },
                );
            });
        });
        let obstacle =
            blocker(regions, actions.selected.as_ref()).filter(|_| !drive.is_inspected());
        // The entire row is a target, including regions narrower than a pixel on the map.
        ui.spacing_mut().item_spacing.y = 2.0;
        let width = ui.available_width();
        let size_width = (width * 0.16).clamp(77.0, 128.0);
        let fs_width = (width * 0.16).clamp(74.0, 120.0);
        let state_width = (width * 0.16).clamp(83.0, 140.0);
        let show_mounts = width >= 615.0
            && regions
                .iter()
                .filter_map(|region| region.partition)
                .any(|p| !p.mount_points.is_empty());
        let mount_width = if show_mounts {
            (width * 0.14).min(160.0)
        } else {
            0.0
        };
        let name_width = width - 2.0 * size_width - fs_width - state_width - mount_width;
        let short = compact(ui);
        let (header, _) =
            ui.allocate_exact_size(vec2(width, if short { 19.0 } else { 24.0 }), Sense::hover());
        let left = header.left();
        let mut columns = vec![
            (left + 28.0, name_width - 36.0, Align::Min),
            (left + name_width, fs_width - 5.0, Align::Min),
            (
                left + name_width + fs_width + mount_width,
                state_width - 5.0,
                Align::Min,
            ),
            (
                header.right() - size_width - 10.0,
                size_width - 8.0,
                Align::Max,
            ),
            (header.right() - 10.0, size_width - 8.0, Align::Max),
        ];
        let mut headings = vec!["Region", "Filesystem", "State", "Size", "Start"];
        if show_mounts {
            columns.push((left + name_width + fs_width, mount_width - 5.0, Align::Min));
            headings.push("Mount point");
        }
        for ((x, _, align), label) in columns.iter().zip(headings) {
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
                vec2(width, if short { 27.0 } else { 32.0 }),
                if enabled {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            actions.respond(&response, drive, regions, region);
            let active = Some(&region.selection) == actions.selected.as_ref();
            let fs = region
                .partition
                .and_then(|part| part.filesystem.as_deref())
                .unwrap_or("—");
            let size = bytes(region.size);
            let start = bytes(region.start);
            let mounts = region
                .partition
                .map(|p| p.mount_points.join(", "))
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "—".into());
            let state = region_state(drive, region);
            let mut label = format!("{} · {fs} · {size} at {start}", region.label());
            if mounts != "—" {
                label.push_str(&format!(" · Mounted at {mounts}"));
            }
            if state != "—" {
                label.push_str(&format!(" · {state}"));
            }
            let blocking = obstacle.is_some_and(|next| next.start == region.start);
            if blocking {
                label.push_str(" · Blocks extension");
            }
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
            } else if blocking {
                painter.rect_filled(row, 5, palette.panel.lerp_to_gamma(palette.warning, 0.10));
                painter.vline(
                    row.left() + 1.5,
                    row.shrink(5.0).y_range(),
                    Stroke::new(3.0_f32, palette.warning),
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
                .zip([region.label(), fs, state, &size, &start, &mounts])
                .enumerate()
            {
                let font = if index == 0 {
                    wiz_ui::fonts::LABEL
                } else {
                    wiz_ui::fonts::REGULAR
                };
                let color = if index == 0 && active {
                    palette.accent
                } else if index == 0 && blocking
                    || index == 2 && matches!(state, "Protected" | "Mounted")
                {
                    palette.warning
                } else if index == 2 && matches!(state, "New" | "Resized") {
                    palette.success
                } else if index == 4 || value == "—" {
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
    text_row(ui, 19.0, |ui| {
        muted(ui, key);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add(egui::Label::new(value).truncate())
                .on_hover_text(value);
        });
    });
}

fn extension(
    drive: &Drive,
    regions: &[Region<'_>],
    selected: &Region<'_>,
) -> (&'static str, String) {
    let Some(part) = selected.partition else {
        return ("", String::new());
    };
    let mut reasons = Vec::new();
    if part.protected || !part.mount_points.is_empty() {
        reasons.push(part.protection_reason.clone().unwrap_or_else(|| {
            if part.protected {
                "Protected partitions cannot be resized.".into()
            } else {
                "Mounted partitions cannot be resized.".into()
            }
        }));
    }
    if drive.stale() {
        reasons.push("This layout is out of date.".into());
    } else if !drive.editable() || drive.plan.usable_extent().is_none() {
        reasons.push("This device has no editable layout.".into());
    }
    let limit = max_partition_size(part, regions);
    if let Some(next) = blocker(regions, Some(&selected.selection)) {
        if let Some(obstacle) = next.partition {
            let mount = obstacle
                .mount_points
                .first()
                .map_or_else(String::new, |path| format!(" · {path}"));
            let later = regions
                .iter()
                .find(|r| r.start > next.start && matches!(r.selection, Selection::Free(_)));
            let gap = later.map_or_else(
                || "No unallocated space follows it.".to_owned(),
                |free| format!("{} free farther right is not adjacent.", bytes(free.size)),
            );
            reasons.push(format!(
                "{}{} ({}) is immediately to the right. {gap}",
                next.label(),
                mount,
                bytes(next.size)
            ));
        } else if drive.plan.usable_extent().is_some() {
            reasons.push(
                "The next sectors are reserved. There is no adjacent unallocated space.".into(),
            );
        }
    } else if limit == part.size_bytes && drive.plan.usable_extent().is_some() {
        reasons.push("The partition reaches the end of the disk.".into());
    }
    if reasons.is_empty() {
        (
            "Extension available",
            format!(
                "{} free to the right. The boundary can grow to {}.",
                bytes(limit - part.size_bytes),
                bytes(limit)
            ),
        )
    } else {
        ("Why can’t I extend?", reasons.join(" "))
    }
}

pub(super) fn show_inspector(
    ui: &mut Ui,
    drive: &Drive,
    regions: &[Region<'_>],
    selected: Option<&Selection>,
) {
    let palette = wiz_ui::palette(ui.ctx());
    surface(ui, |ui| {
        let Some(region) = regions
            .iter()
            .find(|region| Some(&region.selection) == selected)
        else {
            muted(ui, "Select a partition or an unallocated region.");
            return;
        };
        ui.spacing_mut().item_spacing.y = 3.0;
        text_row(ui, 22.0, |ui| {
            let (chip, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
            ui.painter()
                .rect_filled(chip, 2, region_color(region, &palette));
            ui.add(
                egui::Label::new(wiz_ui::fonts::heading(ui.ctx(), region.label()).size(17.0))
                    .truncate(),
            )
            .on_hover_text(region.label());
        });
        let sector = u64::from(drive.plan.disk().logical_sector_size).max(1);
        detail(ui, "Size", &bytes(region.size));
        detail(ui, "Start sector", &(region.start / sector).to_string());
        detail(ui, "Sectors", &(region.size / sector).to_string());
        if let Some(partition) = region.partition {
            if !partition.id.starts_with("planned-") {
                detail(ui, "Partition ID", &partition.id);
            } else {
                detail(ui, "Status", "Pending creation");
            }
            if let Some(fs) = &partition.filesystem {
                detail(ui, "Filesystem", fs);
            }
            for mount in &partition.mount_points {
                detail(ui, "Mounted at", mount);
            }
            if drive.is_inspected() {
                return;
            }
            let (title, message) = extension(drive, regions, region);
            let available = title == "Extension available";
            let color = if available {
                palette.success
            } else {
                palette.warning
            };
            ui.separator();
            text_row(ui, 20.0, |ui| {
                wiz_ui::icons::show(
                    ui,
                    if available { Icon::Forward } else { Icon::Info },
                    16.0,
                    color,
                );
                ui.label(RichText::new(title).color(color).strong());
            });
            ui.add(egui::Label::new(message).wrap());
        } else {
            ui.separator();
            muted(
                ui,
                match region.selection {
                    Selection::Free(_) if drive.editable() => {
                        "Use New partition to allocate this space. Only a partition directly to its left can extend into it."
                    }
                    Selection::Free(_) => "This layout cannot be edited.",
                    _ if drive.plan.usable_extent().is_none() => {
                        "The available partition information cannot confirm whether this space is free."
                    }
                    _ => {
                        "This area is outside the usable partition range. It may contain table metadata or alignment space."
                    }
                },
            );
        }
    });
}
