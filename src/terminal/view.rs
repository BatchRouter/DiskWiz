use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use unicode_width::UnicodeWidthChar;

use crate::PartitionTable;
use crate::cli::terminal_text;
use crate::workspace::{Drive, Region, Selection, bytes, operation_label, regions};

use super::input::{Dialog, FormKind, Input, filtered_settings};
use super::{App, Pane};

pub(super) struct Theme {
    background: Color,
    panel: Color,
    line: Color,
    text: Color,
    muted: Color,
    accent: Color,
    warning: Color,
    error: Color,
    color: bool,
}

impl Theme {
    pub(super) fn load() -> Self {
        if std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty()) {
            return Self {
                background: Color::Reset,
                panel: Color::Reset,
                line: Color::Reset,
                text: Color::Reset,
                muted: Color::Reset,
                accent: Color::Reset,
                warning: Color::Reset,
                error: Color::Reset,
                color: false,
            };
        }
        #[cfg(feature = "desktop")]
        {
            let mut theme = Self::default();
            let palette = wiz_ui::theme::read()
                .ok()
                .flatten()
                .unwrap_or(wiz_ui::Product::DiskWiz)
                .palette();
            let rgb = |value: eframe::egui::Color32| Color::Rgb(value.r(), value.g(), value.b());
            theme.background = rgb(palette.bg);
            theme.panel = rgb(palette.panel);
            theme.line = rgb(palette.line);
            theme.text = rgb(palette.text);
            theme.muted = rgb(palette.muted);
            theme.accent = rgb(palette.accent);
            theme
        }
        #[cfg(not(feature = "desktop"))]
        {
            Self::default()
        }
    }

    fn base(&self) -> Style {
        Style::default().fg(self.text).bg(self.background)
    }

    fn strong(&self) -> Style {
        Style::default()
            .fg(self.accent)
            .add_modifier(Modifier::BOLD)
    }

    fn selected(&self) -> Style {
        if self.color {
            Style::default()
                .fg(self.background)
                .bg(self.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
        }
    }

    fn box_for(&self, name: &str, focused: bool) -> Block<'_> {
        let title = if focused {
            self.strong()
        } else {
            Style::default().fg(self.muted)
        };
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(if focused { self.accent } else { self.line }))
            .style(Style::default().bg(self.panel))
            .title(Span::styled(format!(" {name} "), title))
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            background: Color::Rgb(16, 27, 35),
            panel: Color::Rgb(24, 40, 51),
            line: Color::Rgb(66, 105, 121),
            text: Color::Rgb(239, 248, 251),
            muted: Color::Rgb(176, 202, 212),
            accent: Color::Rgb(110, 211, 240),
            warning: Color::Rgb(255, 207, 135),
            error: Color::Rgb(255, 167, 174),
            color: true,
        }
    }
}

pub(super) fn draw(frame: &mut Frame<'_>, app: &mut App, theme: &Theme) {
    let area = frame.area();
    frame.render_widget(Block::default().style(theme.base()), area);
    if area.width < 36 || area.height < 12 {
        frame.render_widget(
            Paragraph::new("DiskWiz\nResize to at least 36 × 12.\n? Help · q Quit")
                .style(theme.base()),
            area,
        );
        return;
    }
    let [header, nav, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(2),
    ])
    .areas(area);
    let brand = Line::from(vec![
        Span::styled(" DiskWiz ", theme.selected()),
        Span::styled(
            "  Inventory & partition plans",
            Style::default().fg(theme.muted),
        ),
    ]);
    frame.render_widget(Paragraph::new(brand), header);

    let pending = app
        .workspace
        .current()
        .map_or(0, |drive| drive.plan.operations().len());
    let queue = format!(" 4 Queue {pending} ");
    let short_queue = format!(" 4 Q {pending} ");
    let tabs = if area.width >= 45 {
        [" 1 Drives ", " 2 Regions ", " 3 Details ", &queue]
    } else {
        [" 1 Drive ", " 2 Map ", " 3 Info ", &short_queue]
    };
    frame.render_widget(
        Paragraph::new(Line::from(
            tabs.into_iter()
                .enumerate()
                .map(|(index, tab)| {
                    if index == app.pane.index() {
                        Span::styled(tab, theme.selected())
                    } else {
                        Span::styled(tab, Style::default().fg(theme.muted))
                    }
                })
                .collect::<Vec<_>>(),
        )),
        nav,
    );

    let mut details_scroll = app.details_scroll;
    let mut queue_scroll = app.queue_scroll;
    let current = app.workspace.current();
    let layout = current.map_or_else(Vec::new, |drive| regions(&drive.plan));

    if area.width >= 104 && area.height >= 25 {
        let [drives, workspace] =
            Layout::horizontal([Constraint::Length(26), Constraint::Fill(1)]).areas(body);
        let [layout_area, queue_area] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(6)]).areas(workspace);
        let [map, details] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Length(31)]).areas(layout_area);
        show_drives(frame, app, drives, theme);
        show_regions(frame, current, &layout, app, map, theme);
        show_details(
            frame,
            current,
            &layout,
            &mut details_scroll,
            app.pane,
            details,
            theme,
        );
        show_queue(
            frame,
            current,
            &mut queue_scroll,
            app.pane,
            queue_area,
            theme,
        );
    } else {
        match app.pane {
            Pane::Drives => show_drives(frame, app, body, theme),
            Pane::Regions => show_regions(frame, current, &layout, app, body, theme),
            Pane::Details => show_details(
                frame,
                current,
                &layout,
                &mut details_scroll,
                app.pane,
                body,
                theme,
            ),
            Pane::Queue => show_queue(frame, current, &mut queue_scroll, app.pane, body, theme),
        }
    }
    app.details_scroll = details_scroll;
    app.queue_scroll = queue_scroll;
    show_footer(frame, app, footer, theme);
    if let Some(dialog) = &mut app.dialog {
        show_dialog(
            frame,
            dialog,
            app.labels,
            app.image_mib,
            &app.workspace.warnings,
            app.workspace
                .notice
                .as_ref()
                .map(|notice| notice.message.as_str()),
            theme,
        );
    }
}

fn show_drives(frame: &mut Frame<'_>, app: &App, area: Rect, theme: &Theme) {
    let block = theme.box_for("Drives", app.pane == Pane::Drives);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let rows = app.workspace.drives.iter().map(|drive| {
        let active = Some(&drive.key) == app.workspace.current.as_ref();
        let kind = if drive.plan.is_image() {
            "Image draft"
        } else if drive.is_inspected() {
            "Image file"
        } else {
            "Physical"
        };
        let details = format!(
            "{kind}  {}{}",
            bytes(drive.plan.disk().size_bytes),
            if drive.stale() { "  Stale" } else { "" }
        );
        [
            Line::styled(
                format!(
                    "{} {}",
                    if active { ">" } else { " " },
                    terminal_text(&drive.label())
                ),
                if active {
                    theme.selected()
                } else {
                    Style::default()
                },
            ),
            Line::styled(format!("  {details}"), Style::default().fg(theme.muted)),
        ]
    });
    let selected = app
        .workspace
        .drives
        .iter()
        .position(|drive| Some(&drive.key) == app.workspace.current.as_ref());
    let last = selected.map_or(0, |index| 2 * index + 2);
    let offset = last.saturating_sub(usize::from(inner.height));
    let mut lines: Vec<_> = rows.flatten().skip(offset).collect();
    if lines.is_empty() {
        lines.push(Line::from("No drives selected"));
    }
    if !app.workspace.warnings.is_empty() {
        lines.push(Line::styled(
            format!(" i Inventory notes ({})", app.workspace.warnings.len()),
            Style::default().fg(theme.warning),
        ));
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

fn show_regions(
    frame: &mut Frame<'_>,
    drive: Option<&Drive>,
    layout: &[Region<'_>],
    app: &App,
    area: Rect,
    theme: &Theme,
) {
    let block = theme.box_for("Partition layout", app.pane == Pane::Regions);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let Some(drive) = drive else {
        frame.render_widget(
            Paragraph::new("Choose a drive with 1 or press n for a new GPT image.")
                .wrap(ratatui::widgets::Wrap { trim: true }),
            inner,
        );
        return;
    };
    let disk = drive.plan.disk();
    let title = format!(
        "{} · {} · {}",
        terminal_text(&drive.label()),
        bytes(disk.size_bytes),
        disk.table
    );
    let state = drive_state(drive);
    let [head, bar, list] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(1),
        Constraint::Fill(1),
    ])
    .areas(inner);
    frame.render_widget(
        Paragraph::new(vec![
            Line::styled(title, theme.strong()),
            Line::styled(
                state,
                Style::default().fg(if drive.editable() {
                    theme.muted
                } else {
                    theme.warning
                }),
            ),
        ]),
        head,
    );
    frame.render_widget(
        Paragraph::new(map_line(drive, layout, bar.width, app.labels, theme)),
        bar,
    );
    let index = layout
        .iter()
        .position(|region| Some(&region.selection) == drive.selected.as_ref());
    let offset = index.map_or(0, |row| (row + 1).saturating_sub(usize::from(list.height)));
    let rows = layout
        .iter()
        .skip(offset)
        .take(usize::from(list.height))
        .map(|region| {
            let selected = Some(&region.selection) == drive.selected.as_ref();
            let mut line = format!(
                "{} {} · {}",
                if selected { ">" } else { " " },
                bytes(region.size),
                terminal_text(region.label())
            );
            if let Some(fs) = region
                .partition
                .and_then(|partition| partition.filesystem.as_deref())
            {
                line.push_str(" · ");
                line.push_str(&terminal_text(fs));
            }
            Line::styled(
                line,
                if selected {
                    theme.selected()
                } else {
                    Style::default()
                },
            )
        })
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(rows), list);
}

fn drive_state(drive: &Drive) -> &'static str {
    if drive.disconnected {
        "Disconnected · Undo to remove plan"
    } else if drive.stale() {
        "Layout changed · Undo to refresh"
    } else if drive.is_inspected() {
        "Image file · Read-only inspection"
    } else if drive.plan.disk().read_only {
        "Planning disabled for this drive"
    } else if drive.plan.disk().table == PartitionTable::Unknown {
        "Unknown partition table · Planning disabled"
    } else if drive.plan.is_image() {
        "New GPT image draft"
    } else {
        "Physical drive · Read-only access"
    }
}

fn map_line(
    drive: &Drive,
    layout: &[Region<'_>],
    width: u16,
    labels: bool,
    theme: &Theme,
) -> Line<'static> {
    let total = u128::from(drive.plan.disk().size_bytes).max(1);
    let position = |bytes| (u128::from(bytes) * u128::from(width) / total) as usize;
    let mut spans = Vec::new();
    for region in layout {
        let len = position(region.start.saturating_add(region.size))
            .saturating_sub(position(region.start));
        if len == 0 {
            continue;
        }
        let is_selected = Some(&region.selection) == drive.selected.as_ref();
        let (mark, color) = match region.selection {
            Selection::Free(_) => ("░", Color::Rgb(80, 107, 124)),
            Selection::Reserved(_) => ("▒", Color::Rgb(105, 107, 132)),
            Selection::Partition(_) => ("█", partition_color(region)),
        };
        let label = format!(" {} ", terminal_text(region.label()));
        use unicode_width::UnicodeWidthStr;
        let size = label.width();
        let text = if labels && size <= len {
            format!("{label}{}", mark.repeat(len - size))
        } else {
            mark.repeat(len)
        };
        let style = if is_selected {
            theme.selected()
        } else if theme.color {
            Style::default().fg(theme.text).bg(color)
        } else {
            Style::default()
        };
        spans.push(Span::styled(text, style));
    }
    Line::from(spans)
}

fn partition_color(region: &Region<'_>) -> Color {
    let fs = region
        .partition
        .and_then(|partition| partition.filesystem.as_deref())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if fs.contains("ntfs") || fs.contains("refs") {
        Color::Rgb(48, 96, 142)
    } else if fs.contains("fat") || fs.contains("swap") {
        Color::Rgb(118, 91, 52)
    } else if fs.contains("ext") || fs.contains("btrfs") || fs.contains("xfs") {
        Color::Rgb(43, 107, 100)
    } else if fs.contains("apfs") || fs.contains("hfs") {
        Color::Rgb(92, 75, 141)
    } else {
        Color::Rgb(75, 92, 130)
    }
}

fn show_details(
    frame: &mut Frame<'_>,
    drive: Option<&Drive>,
    layout: &[Region<'_>],
    scroll: &mut usize,
    pane: Pane,
    area: Rect,
    theme: &Theme,
) {
    let block = theme.box_for("Region details", pane == Pane::Details);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let mut lines = Vec::new();
    if let Some(drive) = drive {
        let disk = drive.plan.disk();
        let sector = u64::from(disk.logical_sector_size).max(1);
        lines.push(drive_state(drive).to_owned());
        lines.push(format!("Drive ID {}", terminal_text(&disk.id)));
        for (label, value) in [
            ("Model", &disk.model),
            ("Media", &disk.media_type),
            ("Bus", &disk.bus),
        ] {
            if let Some(value) = value {
                lines.push(format!("{label} {}", terminal_text(value)));
            }
        }
        lines.push(format!(
            "Capacity {} ({} bytes)",
            bytes(disk.size_bytes),
            disk.size_bytes
        ));
        lines.push(format!(
            "{} · {} bytes per sector",
            disk.table, disk.logical_sector_size
        ));
        if let Some(region) = drive.selected_region(layout) {
            lines.push(String::new());
            lines.push(terminal_text(region.label()));
            lines.push(format!(
                "Start {} B (sector {})",
                region.start,
                region.start / sector
            ));
            lines.push(format!(
                "Size {} B ({} sectors)",
                region.size,
                region.size / sector
            ));
            if let Some(partition) = region.partition {
                lines.push(format!("Partition ID {}", terminal_text(&partition.id)));
                if let Some(fs) = &partition.filesystem {
                    lines.push(format!("Filesystem {}", terminal_text(fs)));
                }
                if partition.protected {
                    lines.push("Protected partition".to_owned());
                    if let Some(reason) = &partition.protection_reason {
                        lines.push(terminal_text(reason));
                    }
                }
                if !partition.mount_points.is_empty() {
                    lines.push("Mount points".to_owned());
                    lines.extend(
                        partition
                            .mount_points
                            .iter()
                            .map(|mount| format!("  {}", terminal_text(mount))),
                    );
                }
            }
        }
    } else {
        lines.push("Choose a drive with 1 or start a GPT image with n.".into());
    }
    scroll_text(frame, inner, &lines, scroll, Style::default());
}

fn show_queue(
    frame: &mut Frame<'_>,
    drive: Option<&Drive>,
    scroll: &mut usize,
    pane: Pane,
    area: Rect,
    theme: &Theme,
) {
    let count = drive.map_or(0, |drive| drive.plan.operations().len());
    let block = theme.box_for(&format!("Queued changes ({count})"), pane == Pane::Queue);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let mut lines: Vec<String> = if let Some(drive) = drive.filter(|_| count > 0) {
        drive
            .plan
            .operations()
            .iter()
            .enumerate()
            .map(|(index, operation)| {
                format!(
                    "{}  {}",
                    index + 1,
                    terminal_text(&operation_label(drive, operation))
                )
            })
            .collect()
    } else if drive.is_some_and(|drive| !drive.editable()) {
        vec!["Read-only inspection. No changes queued.".into()]
    } else {
        vec!["Choose a region to plan a partition change.".into()]
    };
    if let Some(drive) = drive.filter(|d| d.plan.can_redo() && d.editable()) {
        lines.push("Available to redo (Ctrl+Y)".into());
        lines.extend(
            drive
                .plan
                .redo_operations()
                .iter()
                .rev()
                .map(|op| terminal_text(&operation_label(drive, op))),
        );
    }
    scroll_text(frame, inner, &lines, scroll, Style::default());
}

fn scroll_text(
    frame: &mut Frame<'_>,
    area: Rect,
    lines: &[String],
    scroll: &mut usize,
    style: Style,
) {
    let width = usize::from(area.width).max(1);
    let lines: Vec<_> = lines.iter().flat_map(|line| wrap(line, width)).collect();
    let height = usize::from(area.height);
    *scroll = (*scroll).min(lines.len().saturating_sub(height));
    frame.render_widget(
        Paragraph::new(
            lines
                .into_iter()
                .skip(*scroll)
                .take(height)
                .map(Line::from)
                .collect::<Vec<_>>(),
        )
        .style(style),
        area,
    );
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let cells = ch.width().unwrap_or(0);
        if used > 0 && used + cells > width {
            lines.push(std::mem::take(&mut line));
            used = 0;
        }
        line.push(ch);
        used += cells;
    }
    lines.push(line);
    lines
}

fn show_footer(frame: &mut Frame<'_>, app: &App, area: Rect, theme: &Theme) {
    let pending = app
        .workspace
        .current()
        .map_or(0, |drive| drive.plan.operations().len());
    let (status, color) = if let Some(notice) =
        app.workspace.notice.as_ref().filter(|notice| {
            notice.error && app.workspace.job.as_ref().is_some_and(|job| job.is_write)
        }) {
        (
            format!("{} · Writing disk image", terminal_text(&notice.message)),
            theme.warning,
        )
    } else if let Some(job) = &app.workspace.job {
        (job.label.to_owned(), theme.accent)
    } else if let Some(notice) = &app.workspace.notice {
        (
            terminal_text(&notice.message),
            if notice.error {
                theme.error
            } else {
                theme.accent
            },
        )
    } else {
        (
            format!(
                "{pending} queued · {} inventory notes [i]",
                app.workspace.warnings.len()
            ),
            theme.muted,
        )
    };
    let hint = if area.width >= 93 {
        " ↑↓ Move  o Open  n New  c Create  r Resize  d Delete  u Undo  U Redo  e Export  w Write  ? Help"
    } else if area.width >= 56 {
        " ↑↓ Move  n New image  f Refresh  s Settings  ? Help"
    } else {
        " ↑↓ Move  Tab Views  ? Help  q Quit"
    };
    frame.render_widget(
        Paragraph::new(vec![
            Line::styled(status, Style::default().fg(color)),
            Line::from(hint),
        ]),
        area,
    );
}

const HELP: &[&str] = &[
    "Move between Drives, Regions, Details and Queue with 1–4, Tab or Shift+Tab.",
    "↑/↓ moves the selection or scrolls Details and Queue. PgUp/PgDn jump ten rows. Home/End reach either end.",
    "Enter from Drives opens Regions. The map shows proportional byte ranges, including reserved and unallocated space.",
    "",
    "n    New blank GPT image draft",
    "o    Open an IMG or VHDX file read-only",
    "f/F5 Refresh physical-drive inventory",
    "i    Inventory notes",
    "v    Read the complete status message",
    "c    Queue a partition in selected unallocated space",
    "r    Queue a new boundary for the selected partition",
    "d    Queue partition deletion after confirmation",
    "u    Undo last change (also Ctrl+Z)",
    "U    Redo last undone change (also Ctrl+Y)",
    "e    Export projected layout and operations to a new .json",
    "w    Write a new .img from the image draft after confirmation",
    "s    Settings (also Ctrl+,). Ctrl+F focuses settings search.",
    "?    Show these shortcuts. Esc closes dialogs.",
    "q    Quit (also Ctrl+C). Confirm if changes are queued.",
    "",
    "Forms accept paste. Ctrl+U clears a field. Tab switches fields, Enter continues. Sizes accept bytes, MiB or GiB.",
    "Physical drives are read-only. Queued changes affect a plan. Writing creates a new GPT image file.",
];

fn show_dialog(
    frame: &mut Frame<'_>,
    dialog: &mut Dialog,
    labels: bool,
    image_mib: u64,
    warnings: &[String],
    notice: Option<&str>,
    theme: &Theme,
) {
    let area = frame.area();
    let width = area.width.saturating_sub(2).min(76);
    let height = area.height.saturating_sub(2).min(23);
    let area = Rect::new(
        (area.width - width) / 2,
        (area.height - height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, area);
    let title = match dialog {
        Dialog::Form(form) => match form.kind {
            FormKind::Open => "Inspect image read-only",
            FormKind::NewImage => "New GPT disk image",
            FormKind::Create { .. } => "New partition",
            FormKind::Resize { .. } => "Resize partition boundary",
            FormKind::Export => "Export plan",
            FormKind::ImagePath => "Choose new image path",
            FormKind::Capacity => "Default image capacity",
        },
        Dialog::Delete { .. } => "Queue partition deletion",
        Dialog::Write { .. } => "Write a new image",
        Dialog::Quit { .. } => "Discard plans and quit",
        Dialog::Settings { .. } => "Settings",
        Dialog::Help { .. } => "Keyboard help",
        Dialog::Notes { .. } => "Inventory notes",
        Dialog::Status { .. } => "Status message",
    };
    let block = theme.box_for(title, true);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [body, footer] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(inner);
    let hint = match dialog {
        Dialog::Form(form) => {
            let intro = match &form.kind {
                FormKind::Open => "Read a local .img or .vhdx file without mounting it.".to_owned(),
                FormKind::NewImage => "Blank GPT geometry in memory.".to_owned(),
                FormKind::Create { start, extent } => {
                    format!("{} available at byte {start}.", bytes(*extent))
                }
                FormKind::Resize {
                    name,
                    size,
                    maximum,
                    ..
                } => format!(
                    "{}: {} now; up to {} contiguous.",
                    terminal_text(name),
                    bytes(*size),
                    bytes(*maximum)
                ),
                FormKind::Export => "Save the plan as a new JSON file.".to_owned(),
                FormKind::ImagePath => "Choose a new .img file.".to_owned(),
                FormKind::Capacity => "Sets the size for new drafts this session.".to_owned(),
            };
            let intro_height = wrap(&intro, body.width as usize).len().min(2) as u16;
            let fields_height = (form.fields.len() * 2) as u16;
            let [message, fields, error] = Layout::vertical([
                Constraint::Length(intro_height),
                Constraint::Length(fields_height),
                Constraint::Fill(1),
            ])
            .areas(body);
            scroll_text(
                frame,
                message,
                &[intro],
                &mut 0,
                Style::default().fg(theme.muted),
            );
            for (index, input) in form.fields.iter().enumerate() {
                field(
                    frame,
                    fields,
                    index as u16 * 2,
                    input,
                    form.focus == index,
                    theme,
                );
            }
            if let Some(message) = &form.error {
                scroll_text(
                    frame,
                    error,
                    &[terminal_text(message)],
                    &mut 0,
                    Style::default().fg(theme.error),
                );
            }
            " Enter Continue · Esc Cancel"
        }
        Dialog::Settings {
            search,
            focus,
            error,
        } => {
            field(frame, body, 0, search, *focus == 0, theme);
            let options = filtered_settings(&search.value);
            let lines = if options.is_empty() {
                vec![Line::from("No settings match.")]
            } else {
                options
                    .into_iter()
                    .enumerate()
                    .map(|(index, setting)| {
                        let text = if setting == 0 {
                            format!(
                                " [{}] Show partition labels",
                                if labels { "x" } else { " " }
                            )
                        } else {
                            format!(" New image capacity · {image_mib} MiB")
                        };
                        Line::styled(
                            text,
                            if index + 1 == *focus {
                                theme.selected()
                            } else {
                                Style::default()
                            },
                        )
                    })
                    .collect()
            };
            let options_area = Rect::new(
                body.x,
                body.y + 2,
                body.width,
                body.height.saturating_sub(2),
            );
            frame.render_widget(Paragraph::new(lines), options_area);
            if let Some(message) = error {
                let area = Rect::new(body.x, body.bottom().saturating_sub(1), body.width, 1);
                frame.render_widget(
                    Paragraph::new(message.as_str()).style(Style::default().fg(theme.error)),
                    area,
                );
            }
            " Tab Select · Enter Edit · Esc Back"
        }
        Dialog::Help { scroll } => {
            let lines = HELP
                .iter()
                .map(|line| (*line).to_owned())
                .collect::<Vec<_>>();
            scroll_text(frame, body, &lines, scroll, Style::default());
            " ↑↓ Scroll · Esc Close"
        }
        Dialog::Notes { scroll } => {
            let lines = if warnings.is_empty() {
                vec!["No inventory notes.".into()]
            } else {
                warnings
                    .iter()
                    .map(|warning| terminal_text(warning))
                    .collect()
            };
            scroll_text(frame, body, &lines, scroll, Style::default());
            " ↑↓ Scroll · Esc Close"
        }
        Dialog::Status { scroll } => {
            let lines = [notice.map_or_else(|| "No recent status message.".into(), terminal_text)];
            scroll_text(frame, body, &lines, scroll, Style::default());
            " ↑↓ Scroll · Esc Close"
        }
        Dialog::Delete {
            name, size, scroll, ..
        } => {
            let lines = vec![
                format!(
                    "Remove {} ({}) from the planned layout?",
                    terminal_text(name),
                    bytes(*size)
                ),
                "You can undo this queued operation.".into(),
            ];
            scroll_text(frame, body, &lines, scroll, Style::default());
            " y Confirm · n/Esc Cancel"
        }
        Dialog::Write {
            path,
            resolved,
            available,
            size,
            scroll,
        } => {
            let lines = vec![
                format!("New GPT image · {} ({size} bytes)", bytes(*size)),
                terminal_text(&path.to_string_lossy()),
                format!(
                    "Destination · {}",
                    terminal_text(&resolved.to_string_lossy())
                ),
                format!("Available · {}", bytes(*available)),
                "Only the layout is written and verified. Existing files are preserved.".into(),
            ];
            scroll_text(frame, body, &lines, scroll, Style::default());
            " y Write image · n/Esc Cancel"
        }
        Dialog::Quit { pending } => {
            let lines = vec![format!("Discard {pending} queued change(s) and quit?")];
            scroll_text(frame, body, &lines, &mut 0, Style::default());
            " y Quit · n/Esc Stay"
        }
    };
    frame.render_widget(Paragraph::new(hint).style(theme.strong()), footer);
}

fn field(frame: &mut Frame<'_>, area: Rect, row: u16, input: &Input, focused: bool, theme: &Theme) {
    if row + 1 >= area.height {
        return;
    }
    let label = Rect::new(area.x, area.y + row, area.width, 1);
    let value = Rect::new(area.x, area.y + row + 1, area.width, 1);
    let (text, cursor) = input.visible(value.width);
    frame.render_widget(
        Paragraph::new(input.label).style(Style::default().fg(theme.muted)),
        label,
    );
    frame.render_widget(
        Paragraph::new(text).style(if focused {
            theme.selected()
        } else {
            Style::default()
        }),
        value,
    );
    if focused && value.width > 0 {
        frame.set_cursor_position((value.x + cursor.min(value.width - 1), value.y));
    }
}
