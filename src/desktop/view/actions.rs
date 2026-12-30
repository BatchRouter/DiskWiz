use super::*;

pub(super) fn drive_menu(ui: &mut Ui, drive: &Drive, sample: bool) {
    contextwiz::menu(ui, |ui| {
        let disk = drive.plan.disk();
        ui.add(egui::Label::new(RichText::new(&disk.id).strong()).truncate())
            .on_hover_text(&disk.id);
        if contextwiz::item(ui, "Copy drive ID", "", true) {
            ui.ctx().copy_text(disk.id.clone());
        }
        contextwiz::separator(ui);
        // A sample must never probe the host or start the real USB writer.
        let reason = if sample {
            "Close the sample and open DiskWiz normally to use BootWiz."
        } else {
            "Open BootWiz separately. This window couldn’t verify standard Windows permissions."
        };
        if contextwiz::button(ui, "Open BootWiz", "", !sample && bootwiz::available())
            .on_hover_text("Open the separate BootWiz app to create a bootable USB drive")
            .on_disabled_hover_text(reason)
            .clicked()
        {
            ui.close();
            bootwiz::open(ui.ctx());
        }
    });
}

#[derive(Clone, Copy)]
enum Edit {
    Create,
    Resize,
    Delete,
}

impl Edit {
    fn unavailable(self, drive: &Drive, region: Option<&Region<'_>>) -> Option<&'static str> {
        if drive.stale() {
            return Some("Refresh the drive and undo outdated changes first.");
        }
        if !drive.editable() {
            return Some("This layout cannot be edited.");
        }
        match self {
            Self::Create => (!matches!(region.map(|r| &r.selection), Some(Selection::Free(_))))
                .then_some("Select unallocated space first."),
            Self::Resize | Self::Delete => {
                let Some(region) = region.filter(|r| r.partition.is_some()) else {
                    return Some("Select a partition first.");
                };
                if region.partition.is_some_and(|p| p.write_blocked) {
                    return Some("Windows is using or write-protecting this partition.");
                }
                if region.editable_partition().is_none() {
                    if matches!(self, Self::Resize) {
                        return Some("Protected or mounted partitions cannot be resized.");
                    }
                    if drive.plan.is_image() {
                        return Some(
                            "Protected or mounted partitions cannot be deleted from an image.",
                        );
                    }
                }
                None
            }
        }
    }

    fn dialog(self, drive: &Drive, regions: &[Region<'_>], region: &Region<'_>) -> Option<Dialog> {
        if self.unavailable(drive, Some(region)).is_some() {
            return None;
        }
        Some(match self {
            Self::Create => Dialog::create(region.start, region.size),
            Self::Resize => {
                let part = region.editable_partition()?;
                Dialog::resize(
                    part.id.clone(),
                    display_name(part).to_owned(),
                    part.size_bytes,
                    max_partition_size(part, regions),
                )
            }
            Self::Delete => Dialog::delete(region.partition?),
        })
    }
}

/// The map, tiny markers and table share one selection and can only request
/// the same dialogs as the toolbar. No menu command stages or runs an edit.
pub(super) struct RegionActions {
    pub(super) selected: Option<Selection>,
    pub(super) dialog: Option<Dialog>,
    pub(super) enabled: bool,
}

impl RegionActions {
    pub(super) fn respond(
        &mut self,
        response: &egui::Response,
        drive: &Drive,
        regions: &[Region<'_>],
        region: &Region<'_>,
    ) {
        if !self.enabled {
            return;
        }
        if response.clicked() || response.secondary_clicked() {
            self.selected = Some(region.selection.clone());
        }
        if self.selected.as_ref() != Some(&region.selection) {
            return;
        }
        let menu_id = response.id.with((
            &drive.key,
            region.start,
            region.size,
            region.partition.map(|p| &p.id),
        ));
        egui::Popup::context_menu(response).id(menu_id).show(|ui| {
            contextwiz::menu(ui, |ui| {
                let description = format!("{} · {}", region.label(), bytes(region.size));
                ui.add(egui::Label::new(RichText::new(&description).strong()).truncate())
                    .on_hover_text(&description);
                let commands: &[(Edit, &str)] = match region.selection {
                    _ if drive.is_inspected() => &[],
                    Selection::Free(_) => &[(Edit::Create, "New partition…")],
                    Selection::Partition(_) => &[
                        (Edit::Resize, "Resize boundary…"),
                        (Edit::Delete, "Delete partition…"),
                    ],
                    Selection::Reserved(_) => &[],
                };
                for &(edit, label) in commands {
                    let reason = edit.unavailable(drive, Some(region));
                    if contextwiz::button(ui, label, "", reason.is_none())
                        .on_disabled_hover_text(reason.unwrap_or_default())
                        .clicked()
                    {
                        ui.close();
                        self.dialog = edit.dialog(drive, regions, region);
                    }
                }
                contextwiz::separator(ui);
                if contextwiz::item(ui, "Copy details", "", true) {
                    let mut details = format!(
                        "{}\n{}\nStart: {} bytes\nSize: {} bytes",
                        drive.plan.disk().id,
                        region.label(),
                        region.start,
                        region.size
                    );
                    if let Some(partition) = region.partition {
                        details.push_str(&format!("\nPartition ID: {}", partition.id));
                    }
                    ui.ctx().copy_text(details);
                }
                if contextwiz::item(ui, "Copy start sector", "", true) {
                    let sector = u64::from(drive.plan.disk().logical_sector_size).max(1);
                    ui.ctx().copy_text((region.start / sector).to_string());
                }
            });
        });
    }

    pub(super) fn toolbar(&mut self, ui: &mut Ui, drive: &Drive, regions: &[Region<'_>]) {
        let palette = wiz_ui::palette(ui.ctx());
        let region = regions
            .iter()
            .find(|r| Some(&r.selection) == self.selected.as_ref());
        ui.horizontal(|ui| {
            for (edit, button, tooltip) in [
                (
                    Edit::Create,
                    Button::secondary(Icon::Plus, "New partition"),
                    "Create a partition in the selected unallocated space.",
                ),
                (
                    Edit::Resize,
                    Button::secondary(Icon::Edit, "Resize boundary"),
                    if drive.plan.is_image() {
                        "Change the partition boundary in the new image."
                    } else {
                        "Move the boundary in the plan. Physical drives stay read-only."
                    },
                ),
                (
                    Edit::Delete,
                    Button::quiet(Icon::Trash, "Delete"),
                    "Review what removal would mean before adding it to the plan.",
                ),
            ] {
                let reason = edit.unavailable(drive, region);
                let response = ui
                    .add_enabled(self.enabled && reason.is_none(), button)
                    .on_disabled_hover_text(reason.unwrap_or("Finish the current task first."));
                if let Some(region) = region
                    && response
                        .on_hover_text(format!(
                            "{} · {}\n{tooltip}",
                            region.label(),
                            bytes(region.size)
                        ))
                        .clicked()
                {
                    self.dialog = edit.dialog(drive, regions, region);
                }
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
                    egui::Label::new(RichText::new(visible).small().color(palette.muted))
                        .truncate(),
                )
                .on_hover_text(text);
            }
        });
    }
}
