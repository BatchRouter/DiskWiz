use super::*;

pub(super) fn region_color(region: &Region<'_>, palette: &Palette) -> Color32 {
    match &region.selection {
        Selection::Free(_) => palette.muted,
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
                .lerp_to_gamma(tint, if palette.light { 0.90 } else { 0.86 })
        }
    }
}

// Use one axis for both layouts. In zoom mode each interval, including
// intervals that only exist in the original layout, gets a minimum hit area.
struct Axis {
    points: Vec<(u64, f32)>,
    width: f32,
}

impl Axis {
    fn new(
        total: u64,
        width: f32,
        after: &[Region<'_>],
        before: &[Region<'_>],
        zoom: bool,
    ) -> Self {
        let mut stops = vec![0, total];
        if zoom {
            stops.extend(after.iter().chain(before).map(|region| region.start));
            stops.sort_unstable();
            stops.dedup();
        }
        let minimum = if zoom { 96.0 } else { 0.0 };
        let expanded = minimum * (stops.len() - 1) as f32;
        let width = width.max(expanded);
        let points = stops
            .into_iter()
            .enumerate()
            .map(|(i, byte)| {
                let ratio = byte as f64 / total.max(1) as f64;
                (byte, i as f32 * minimum + (width - expanded) * ratio as f32)
            })
            .collect();
        Self { points, width }
    }

    fn x(&self, byte: u64) -> f32 {
        if self.points.len() == 2 {
            return self.width * (byte as f64 / self.points[1].0.max(1) as f64) as f32;
        }
        let index = self.points.partition_point(|(start, _)| *start < byte);
        self.points[index.min(self.points.len() - 1)].1
    }
}

pub(super) fn show_map(
    ui: &mut Ui,
    drive: &Drive,
    layout: &[Region<'_>],
    actions: &mut RegionActions,
    labels: bool,
    state: &mut ViewState,
) {
    let enabled = actions.enabled;
    let disk = drive.plan.disk();
    let pending = !drive.plan.operations().is_empty();
    let wide = ui.available_width() >= 710.0;
    ui.horizontal(|ui| {
        if wide {
            heading(
                ui,
                if pending {
                    "Layout preview"
                } else {
                    "Partition map"
                },
                18.0,
            );
            ui.separator();
        }
        let summary = if state.zoom {
            "Expanded · not to scale".to_owned()
        } else if crate::plan::is_whole_device_volume(disk) {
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
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add_enabled(
                    enabled,
                    Button::tab(
                        state.zoom,
                        Icon::Search,
                        if state.zoom {
                            "Reset zoom"
                        } else {
                            "Expand map"
                        },
                    ),
                )
                .on_hover_text(
                    "Expand small regions so every partition can be selected. Sizes remain exact.",
                )
                .clicked()
            {
                state.zoom = !state.zoom;
            }
            if !drive.is_inspected()
                && ui
                    .add_enabled(
                        enabled && pending,
                        Button::tab(pending && state.compare, Icon::Map, "Compare"),
                    )
                    .on_hover_text("Compare the original layout with pending changes")
                    .on_disabled_hover_text("Queue a change to compare it with the original layout")
                    .clicked()
            {
                state.compare = !state.compare;
            }
        });
    });
    let original = (pending && state.compare).then(|| drive.plan.original_plan());
    let before = original.as_ref().map(regions).unwrap_or_default();
    let gutter = if before.is_empty() { 0.0 } else { 64.0 };
    let axis = Axis::new(
        disk.size_bytes,
        ui.available_width() - gutter,
        layout,
        &before,
        state.zoom,
    );
    let short = ui.ctx().content_rect().height() < 560.0;
    egui::ScrollArea::horizontal()
        .id_salt(("partition-map", &drive.key, state.zoom))
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            if !before.is_empty() {
                for (name, row, active) in [
                    ("Before", before.as_slice(), false),
                    ("After", layout, true),
                ] {
                    ui.push_id(name, |ui| {
                        ui.horizontal(|ui| {
                            ui.add_sized(
                                vec2(gutter - ui.spacing().item_spacing.x, 20.0),
                                egui::Label::new(RichText::new(name).strong()),
                            );
                            Track {
                                axis: &axis,
                                total: disk.size_bytes,
                                interactive: active,
                                drive,
                                enabled,
                                labels,
                                height: if short { 36.0 } else { 52.0 },
                            }
                            .draw(ui, row, actions);
                        });
                    });
                }
            } else {
                Track {
                    axis: &axis,
                    total: disk.size_bytes,
                    interactive: true,
                    drive,
                    enabled,
                    labels,
                    height: if compact(ui) {
                        52.0
                    } else if short {
                        72.0
                    } else {
                        86.0
                    },
                }
                .draw(ui, layout, actions);
            }
        });
}

struct Track<'a> {
    axis: &'a Axis,
    total: u64,
    interactive: bool,
    drive: &'a Drive,
    enabled: bool,
    labels: bool,
    height: f32,
}

impl Track<'_> {
    fn draw(&self, ui: &mut Ui, regions: &[Region<'_>], actions: &mut RegionActions) {
        let palette = wiz_ui::palette(ui.ctx());
        let total = self.total;
        let enabled = self.interactive && self.enabled;
        let (track, _) = ui.allocate_exact_size(vec2(self.axis.width, self.height), Sense::hover());
        ui.painter().rect_filled(track, 6, palette.surface);
        let x = |byte: u64| track.left() + self.axis.x(byte);
        let obstacle = details::blocker(regions, actions.selected.as_ref())
            .filter(|_| self.interactive && !self.drive.is_inspected());
        let mut tiny = Vec::new();
        for region in regions {
            let rect = Rect::from_min_max(
                pos2(x(region.start), track.top()),
                pos2(x(region.start.saturating_add(region.size)), track.bottom()),
            );
            if region.partition.is_some() && rect.width() < 12.0 {
                tiny.push((rect.center().x, region));
            }
            if rect.width() <= 0.0 {
                continue;
            }
            let active = self.interactive && actions.selected.as_ref() == Some(&region.selection);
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
                    if self.interactive {
                        region.label().to_owned()
                    } else {
                        format!("Before · {} · {}", region.label(), bytes(region.size))
                    },
                )
            });
            if self.interactive {
                actions.respond(&response, self.drive, regions, region);
            }
            let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
            let tint = region_color(region, &palette);
            let mut fill = if region.partition.is_some() {
                palette
                    .panel
                    .lerp_to_gamma(tint, if active { 0.40 } else { 0.23 })
            } else if matches!(region.selection, Selection::Free(_)) {
                palette.bg
            } else {
                palette.surface
            };
            if response.hovered() {
                fill = fill.lerp_to_gamma(palette.strong(), 0.06);
            }
            painter.rect_filled(rect, 4, fill);
            if region.partition.is_some() {
                painter.rect_filled(
                    Rect::from_min_size(rect.min, vec2(rect.width(), 5.0)),
                    1,
                    tint,
                );
            }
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
                if active && rect.width() >= 26.0 && rect.height() >= 64.0 {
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
            if self.labels && rect.width() >= 60.0 {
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
                let offset = if rect.height() >= 48.0 && detail.size().x <= rect.width() - 8.0 {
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
            let note = if obstacle.is_some_and(|next| next.start == region.start) {
                "\nBlocks extension of the selected partition"
            } else {
                ""
            };
            response.on_hover_text(format!(
                "{} · {}\nStarts at byte {}\n{} bytes{note}",
                region.label(),
                bytes(region.size),
                region.start,
                region.size
            ));
        }
        // The obstruction may be narrower than a pixel. Mark its boundary
        // after drawing the track so a neighboring fill cannot cover it.
        if let Some(next) = obstacle {
            let edge = x(next.start).clamp(track.left(), (track.right() - 2.0).max(track.left()));
            let painter = ui.painter().with_clip_rect(track.intersect(ui.clip_rect()));
            painter.vline(edge, track.y_range(), Stroke::new(3.0_f32, palette.warning));
            let bottom = pos2(edge, track.bottom());
            painter.add(egui::Shape::convex_polygon(
                vec![
                    bottom - vec2(7.0, 0.0),
                    bottom - vec2(0.0, 7.0),
                    bottom + vec2(7.0, 0.0),
                ],
                palette.warning,
                Stroke::NONE,
            ));
        }
        self.mark_small_partitions(ui, track, &tiny, regions, actions);
    }

    // Keep every segment at byte scale. Pins occupy just the top of the
    // track so the amber extension marker remains visible below them.
    fn mark_small_partitions(
        &self,
        ui: &mut Ui,
        track: Rect,
        mut tiny: &[(f32, &Region<'_>)],
        regions: &[Region<'_>],
        actions: &mut RegionActions,
    ) {
        if tiny.is_empty() || track.width() < 20.0 {
            return;
        }
        let palette = wiz_ui::palette(ui.ctx());
        let enabled = self.interactive && self.enabled;
        let painter = ui.painter().with_clip_rect(track.intersect(ui.clip_rect()));
        let pin_x = |x: f32| x.clamp(track.left() + 10.0, track.right() - 10.0);
        while let Some(&(anchor, first)) = tiny.first() {
            // Adjacent subpixel partitions share one target. Every name
            // appears in its tooltip and repeated clicks cycle the group.
            let x = pin_x(anchor);
            let end = tiny.partition_point(|(pos, _)| pin_x(*pos) < x + 20.0);
            let (group, rest) = tiny.split_at(end);
            tiny = rest;
            let active = group.iter().position(|(_, region)| {
                self.interactive && actions.selected.as_ref() == Some(&region.selection)
            });
            let center = pos2(x, track.top() + 9.0);
            let target = Rect::from_center_size(center, vec2(20.0, 18.0));
            let response = ui.interact(
                target,
                ui.id().with(("pin", first.start)),
                if enabled {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            let mut description = group
                .iter()
                .map(|(_, region)| format!("{} · {}", region.label(), bytes(region.size)))
                .collect::<Vec<_>>()
                .join("\n");
            if group.len() > 1 && self.interactive {
                description.push_str("\nSelect again to cycle through these partitions.");
            }
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::SelectableLabel,
                    enabled,
                    active.is_some(),
                    &description,
                )
            });
            if self.interactive {
                // A context click targets the selected member without cycling it.
                let i = if response.clicked() {
                    active.map_or(0, |i| (i + 1) % group.len())
                } else {
                    active.unwrap_or_default()
                };
                actions.respond(&response, self.drive, regions, group[i].1);
            }
            let stroke = if active.is_some() || response.has_focus() || response.hovered() {
                palette.accent
            } else {
                palette.text
            };
            for &(pos, _) in group {
                let tip = pos2(pos, track.top() + 19.0);
                painter.line_segment([center, tip], Stroke::new(4.0_f32, palette.bg));
                painter.line_segment([center, tip], Stroke::new(2.0_f32, stroke));
            }
            painter.circle_filled(center, 7.0, palette.bg);
            painter.circle(
                center,
                5.0,
                region_color(first, &palette),
                Stroke::new(2.0_f32, stroke),
            );
            if group.len() > 1 {
                painter.circle_filled(center, 8.0, palette.text);
                painter.text(
                    center,
                    Align2::CENTER_CENTER,
                    group.len(),
                    egui::FontId::proportional(11.0),
                    palette.bg,
                );
            }
            response.on_hover_text(description);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::MIB;
    use crate::{Operation, Plan};

    #[test]
    fn expanded_map_keeps_the_same_axis_after_resize() {
        let mut plan = Plan::new_image(128 * MIB).unwrap();
        plan.stage(Operation::Create {
            start_bytes: MIB,
            size_bytes: MIB,
            name: "Small".into(),
        })
        .unwrap();
        let before = regions(&plan);
        let mut after = plan.clone();
        after
            .stage(Operation::Resize {
                partition_id: plan.disk().partitions[0].id.clone(),
                size_bytes: MIB + 512,
            })
            .unwrap();
        let axis = Axis::new(128 * MIB, 560.0, &regions(&after), &before, true);
        assert!(axis.x(2 * MIB + 512) - axis.x(2 * MIB) >= 65.0);
        assert_eq!(axis.x(0), 0.0);
        assert_eq!(axis.x(128 * MIB), 560.0);
    }
}
