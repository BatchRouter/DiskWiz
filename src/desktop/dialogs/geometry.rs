use super::{Drive, MIB, Size, bytes};
use eframe::egui::{
    CursorIcon, EventFilter, Key, Modifiers, Rect, Sense, Stroke, StrokeKind, Ui, WidgetInfo,
    accesskit::Action, pos2, vec2,
};

fn sector_size(drive: Option<&Drive>) -> Result<u64, String> {
    drive
        .map(|drive| u64::from(drive.plan.disk().logical_sector_size))
        .ok_or_else(|| "Select a disk or image first.".into())
}

impl Size {
    pub(super) fn partition_bytes(
        &self,
        drive: Option<&Drive>,
        maximum: u64,
    ) -> Result<u64, String> {
        let value = self.parse()?;
        let sector = sector_size(drive)?;
        if value > maximum {
            return Err(format!("Only {maximum} contiguous bytes are available."));
        }
        if !value.is_multiple_of(sector) {
            return Err(format!(
                "Use a multiple of {sector} bytes to align to sectors."
            ));
        }
        Ok(value)
    }

    pub(super) fn partition_editor(
        &mut self,
        ui: &mut Ui,
        drive: Option<&Drive>,
        start: u64,
        maximum: u64,
        old: Option<u64>,
    ) {
        let Ok(sector) = sector_size(drive) else {
            return;
        };
        let mut limits = format!(
            "Fixed start {}  ·  Maximum {}",
            bytes(start),
            bytes(maximum)
        );
        if let Some(old) = old {
            limits.push_str(&format!("  ·  Current {}", bytes(old)));
        }
        ui.label(limits).on_hover_text(format!(
            "First byte {start}\nMaximum size {maximum} bytes\nOnly adjacent free space can be used."
        ));
        self.show(ui, Some(maximum));
        self.boundary_bar(ui, maximum, sector, old);
        match self.partition_bytes(drive, maximum) {
            Ok(value) => {
                let free = maximum - value;
                let change = match old {
                    Some(old) if old > value => format!("Shrink by {}", bytes(old - value)),
                    Some(old) if old < value => format!("Grow by {}", bytes(value - old)),
                    Some(_) => "Drag the end to resize".into(),
                    None => format!("New partition {}", bytes(value)),
                };
                ui.label(format!("{change}  ·  {} free after", bytes(free)))
                    .on_hover_text(format!(
                        "{value} bytes in partition\n{free} bytes free after"
                    ));
                ui.weak(format!(
                    "Sectors {}–{}  ·  {sector} bytes per sector",
                    start / sector,
                    start / sector + value / sector - 1
                ));
            }
            Err(error) => {
                ui.colored_label(wiz_ui::palette(ui.ctx()).danger, error);
                ui.weak(format!("Minimum one sector  ·  {sector} bytes per sector"));
            }
        }
    }

    fn boundary_bar(&mut self, ui: &mut Ui, maximum: u64, sector: u64, old: Option<u64>) {
        let (rect, mut response) =
            ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click_and_drag());
        let track = rect.shrink2(vec2(7.0, 5.0));
        let current = self.parse().unwrap_or(sector).clamp(sector, maximum);
        if response.has_focus() {
            ui.memory_mut(|memory| {
                memory.set_focus_lock_filter(
                    response.id,
                    EventFilter {
                        horizontal_arrows: true,
                        ..Default::default()
                    },
                );
            });
        }
        let focused = response.has_focus();
        let mut next = ui.input_mut(|input| {
            let decrement = input.num_accesskit_action_requests(response.id, Action::Decrement) > 0;
            let increment = input.num_accesskit_action_requests(response.id, Action::Increment) > 0;
            let mut key = |k| focused && input.consume_key(Modifiers::NONE, k);
            let aligned = (current / sector).max(1) * sector;
            if key(Key::Home) {
                Some(sector)
            } else if key(Key::End) {
                Some(maximum)
            } else if key(Key::ArrowLeft) || decrement {
                Some(aligned.saturating_sub(sector).max(sector))
            } else if key(Key::ArrowRight) || increment {
                Some(aligned.saturating_add(sector).min(maximum))
            } else {
                None
            }
        });
        if (response.clicked() || response.dragged())
            && let Some(pos) = response.interact_pointer_pos()
        {
            response.request_focus();
            let fraction = (pos.x - track.left()) / track.width();
            next = Some(pointer_size(fraction, maximum, sector));
        }
        if let Some(next) = next {
            *self = Self::new(next);
            response.mark_changed();
        }
        let value = self
            .parse()
            .ok()
            .filter(|n| *n <= maximum && n.is_multiple_of(sector));
        response.widget_info(|| {
            WidgetInfo::slider(true, value.unwrap_or(0) as f64, "Partition size in bytes")
        });
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_min_numeric_value(sector as f64);
            node.set_max_numeric_value(maximum as f64);
            node.set_numeric_value_step(sector as f64);
            if value.is_some_and(|size| size > sector) {
                node.add_action(Action::Decrement);
            }
            if value.is_some_and(|size| size < maximum) {
                node.add_action(Action::Increment);
            }
        });
        let palette = wiz_ui::palette(ui.ctx());
        let painter = ui.painter();
        painter.rect_filled(track, 4, palette.bg);
        let border = if response.has_focus() || response.hovered() {
            Stroke::new(2.0_f32, palette.accent)
        } else {
            Stroke::new(1.0_f32, palette.line)
        };
        let edge = |n: u64| track.left() + track.width() * (n as f64 / maximum as f64) as f32;
        if let Some(size) = value {
            let mut selected = track;
            selected.set_right(edge(size));
            let mut free = track;
            free.set_left(selected.right());
            let fill = palette
                .panel
                .lerp_to_gamma(palette.accent, if palette.light { 0.35 } else { 0.48 });
            painter.rect_filled(selected, 4, fill);
            for (area, label) in [
                (selected, bytes(size)),
                (free, format!("{} free", bytes(maximum - size))),
            ] {
                let font = wiz_ui::fonts::font(ui.ctx(), 14.0, wiz_ui::fonts::LABEL);
                let text = painter.layout_no_wrap(label, font, palette.text);
                if text.size().x + 24.0 <= area.width() {
                    painter.galley(area.center() - text.size() * 0.5, text, palette.text);
                }
            }
            if let Some(old) = old {
                // Mark the current end without crossing the size labels.
                for y in [track.top(), track.bottom() - 7.0] {
                    painter.vline(edge(old), y..=y + 7.0, Stroke::new(2.0_f32, palette.text));
                }
            }
        }
        painter.rect_stroke(track, 4, border, StrokeKind::Inside);
        if let Some(size) = value {
            let handle = Rect::from_center_size(
                pos2(edge(size), rect.center().y),
                vec2(14.0, rect.height() - 2.0),
            );
            painter.rect_filled(handle, 4, palette.accent);
            for dx in [-2.0, 2.0] {
                painter.vline(
                    handle.center().x + dx,
                    handle.shrink(12.0).y_range(),
                    Stroke::new(1.0_f32, palette.ink),
                );
            }
        }
        response
            .on_hover_cursor(CursorIcon::ResizeHorizontal)
            .on_hover_text("Drag to set the end. Left and Right adjust one sector. Home and End select the minimum and maximum.");
    }
}

/// Pointer edits snap to whole MiB when practical. The end stop always
/// includes the last usable sector, even for an uneven GPT tail.
fn pointer_size(fraction: f32, maximum: u64, sector: u64) -> u64 {
    if fraction >= 1.0 {
        return maximum;
    }
    let step = if maximum >= 16 * MIB { MIB } else { sector };
    let units = (f64::from(fraction) * maximum as f64 / step as f64).round() as u64;
    units.saturating_mul(step).clamp(sector, maximum)
}
