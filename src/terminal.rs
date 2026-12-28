mod input;
mod view;

use std::io::{self, Stdout};
use std::time::{Duration, Instant};

use crossterm::cursor::{Hide, Show};
use crossterm::event::{
    self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

use crate::Operation;
use crate::workspace::{
    DEFAULT_IMAGE_MIB, MIB, Selection, Workspace, default_partition_size, display_name,
    max_partition_size, regions,
};

use self::input::{Dialog, Form, FormKind, Input};
use self::view::Theme;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pane {
    Drives,
    Regions,
    Details,
    Queue,
}

impl Pane {
    fn index(self) -> usize {
        match self {
            Self::Drives => 0,
            Self::Regions => 1,
            Self::Details => 2,
            Self::Queue => 3,
        }
    }

    fn from_index(index: usize) -> Self {
        [Self::Drives, Self::Regions, Self::Details, Self::Queue][index]
    }
}

struct App {
    workspace: Workspace,
    pane: Pane,
    dialog: Option<Dialog>,
    details_scroll: usize,
    queue_scroll: usize,
    labels: bool,
    image_mib: u64,
    exit: bool,
}

impl Default for App {
    fn default() -> Self {
        Self {
            workspace: Workspace::default(),
            pane: Pane::Regions,
            dialog: None,
            details_scroll: 0,
            queue_scroll: 0,
            labels: true,
            image_mib: DEFAULT_IMAGE_MIB,
            exit: false,
        }
    }
}

impl App {
    fn handle(&mut self, event: Event) {
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => self.key(key),
            Event::Paste(value) => {
                if let Some(dialog) = &mut self.dialog {
                    dialog.paste(&value);
                }
            }
            _ => {}
        }
    }

    fn key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.quit();
            return;
        }
        if let Some(mut dialog) = self.dialog.take() {
            if !dialog.key(key, self) {
                self.dialog = Some(dialog);
            }
            return;
        }

        let step = match key.code {
            KeyCode::Up => Some(-1),
            KeyCode::Down => Some(1),
            KeyCode::PageUp => Some(-10),
            KeyCode::PageDown => Some(10),
            KeyCode::Home => Some(isize::MIN),
            KeyCode::End => Some(isize::MAX),
            _ => None,
        };
        if let Some(step) = step {
            self.move_selection(step);
            return;
        }

        if key.kind != KeyEventKind::Press {
            return;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('z') if self.workspace.job.is_none() => self.undo(),
                KeyCode::Char('y') if self.workspace.job.is_none() => self.redo(),
                KeyCode::Char(',') => self.settings(),
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Tab => self.pane = Pane::from_index((self.pane.index() + 1) % 4),
            KeyCode::BackTab => self.pane = Pane::from_index((self.pane.index() + 3) % 4),
            KeyCode::Char(digit @ '1'..='4') => {
                self.pane = Pane::from_index(digit as usize - '1' as usize);
            }
            KeyCode::Enter if self.pane == Pane::Drives => self.pane = Pane::Regions,
            KeyCode::Char('?') | KeyCode::F(1) => self.dialog = Some(Dialog::Help { scroll: 0 }),
            KeyCode::Char('i') => self.dialog = Some(Dialog::Notes { scroll: 0 }),
            KeyCode::Char('v') => self.dialog = Some(Dialog::Status { scroll: 0 }),
            KeyCode::Char('s') => self.settings(),
            KeyCode::Char('q') => self.quit(),
            _ if self.workspace.job.is_some() => {}
            KeyCode::F(5) | KeyCode::Char('f') => self.workspace.refresh(|| {}),
            KeyCode::Char('o') => self.form(FormKind::Open, vec![Input::new("Path", "")]),
            KeyCode::Char('n') => {
                self.form(
                    FormKind::NewImage,
                    vec![Input::size("Capacity", self.image_mib * MIB)],
                );
            }
            KeyCode::Char('c') => self.edit_partition('c'),
            KeyCode::Char('r') => self.edit_partition('r'),
            KeyCode::Char('d') | KeyCode::Delete => self.edit_partition('d'),
            KeyCode::Char('u') => self.undo(),
            KeyCode::Char('U') => self.redo(),
            KeyCode::Char('e') => self.output_path(false),
            KeyCode::Char('w') => self.output_path(true),
            _ => {}
        }
    }

    fn move_selection(&mut self, step: isize) {
        let shifted = |i: usize, n: usize| i.saturating_add_signed(step).min(n.saturating_sub(1));
        match self.pane {
            Pane::Drives => {
                if let Some(index) = self
                    .workspace
                    .drives
                    .iter()
                    .position(|drive| Some(&drive.key) == self.workspace.current.as_ref())
                {
                    let drive = &self.workspace.drives[shifted(index, self.workspace.drives.len())];
                    if Some(&drive.key) != self.workspace.current.as_ref() {
                        self.workspace.current = Some(drive.key.clone());
                        self.workspace.notice = None;
                        self.reset_scroll();
                    }
                }
            }
            Pane::Regions => {
                if let Some(drive) = self.workspace.current_mut() {
                    let layout = regions(&drive.plan);
                    if !layout.is_empty() {
                        let current = layout
                            .iter()
                            .position(|region| Some(&region.selection) == drive.selected.as_ref());
                        let next = current.map_or(0, |index| shifted(index, layout.len()));
                        if Some(&layout[next].selection) != drive.selected.as_ref() {
                            drive.selected = Some(layout[next].selection.clone());
                            self.details_scroll = 0;
                        }
                    }
                }
            }
            Pane::Details => {
                self.details_scroll = self.details_scroll.saturating_add_signed(step);
            }
            Pane::Queue => {
                self.queue_scroll = self.queue_scroll.saturating_add_signed(step);
            }
        }
    }

    fn reset_scroll(&mut self) {
        self.details_scroll = 0;
        self.queue_scroll = 0;
    }

    fn edit_partition(&mut self, action: char) {
        let Some(drive) = self.workspace.current() else {
            self.workspace.notify("Choose a drive first.", true);
            return;
        };
        if !drive.editable() {
            self.workspace.notify(
                "Planning is disabled for this drive. See its layout status.",
                true,
            );
            return;
        }
        let layout = regions(&drive.plan);
        let Some(region) = drive.selected_region(&layout) else {
            self.workspace.notify("Choose a region first.", true);
            return;
        };
        if action == 'c' {
            if let Selection::Free(start) = region.selection {
                self.form(
                    FormKind::Create {
                        start,
                        extent: region.size,
                    },
                    vec![
                        Input::new("Name (optional)", ""),
                        Input::size("Size", default_partition_size(region.size)),
                    ],
                );
            } else {
                self.workspace
                    .notify("Select unallocated space to create a partition.", true);
            }
        } else if let Some(partition) = region.editable_partition() {
            let id = partition.id.clone();
            let name = display_name(partition).to_owned();
            let size = partition.size_bytes;
            if action == 'r' {
                self.form(
                    FormKind::Resize {
                        id,
                        name,
                        size,
                        maximum: max_partition_size(partition, &layout),
                    },
                    vec![Input::size("New size", size)],
                );
            } else {
                self.dialog = Some(Dialog::Delete {
                    id,
                    name,
                    size,
                    scroll: 0,
                });
            }
        } else {
            self.workspace
                .notify("Select an unmounted, unprotected partition.", true);
        }
    }

    fn output_path(&mut self, image: bool) {
        let Some(drive) = self.workspace.current() else {
            self.workspace.notify("Choose a drive first.", true);
            return;
        };
        if drive.stale() || (image && !drive.plan.is_image()) {
            self.workspace.notify(
                if image {
                    "Choose an image draft to write a new .img file."
                } else {
                    "Undo queued changes on the stale drive before exporting."
                },
                true,
            );
            return;
        }
        let (kind, path) = if image {
            (FormKind::ImagePath, "diskwiz.img")
        } else {
            (FormKind::Export, "diskwiz-plan.json")
        };
        self.form(kind, vec![Input::new("Path", path)]);
    }

    fn form(&mut self, kind: FormKind, fields: Vec<Input>) {
        self.dialog = Some(Dialog::Form(Form::new(kind, fields)));
    }

    fn settings(&mut self) {
        self.dialog = Some(Dialog::Settings {
            search: Input::new("Search", ""),
            focus: 0,
            error: None,
        });
    }

    fn undo(&mut self) {
        self.workspace.undo();
        self.reset_scroll();
    }

    fn redo(&mut self) {
        self.workspace.redo();
        self.reset_scroll();
    }

    fn submit(&mut self, form: &Form) -> Result<(), String> {
        match &form.kind {
            FormKind::Open => {
                let path = &form.fields[0].value;
                if path.trim().is_empty() {
                    return Err("Enter the path to an IMG or VHDX file.".into());
                }
                self.workspace.open_image(path.into(), || {});
                self.pane = Pane::Regions;
            }
            FormKind::NewImage => {
                self.workspace.new_image(form.fields[0].parse_size()?)?;
                self.pane = Pane::Regions;
            }
            FormKind::Create { start, .. } => self.workspace.stage(Operation::Create {
                start_bytes: *start,
                size_bytes: form.fields[1].parse_size()?,
                name: form.fields[0].value.trim().to_owned(),
            })?,
            FormKind::Resize { id, size, .. } => {
                let size_bytes = form.fields[0].parse_size()?;
                if size_bytes == *size {
                    return Err("Choose a different partition size.".into());
                }
                self.workspace.stage(Operation::Resize {
                    partition_id: id.clone(),
                    size_bytes,
                })?;
            }
            FormKind::Export => self.workspace.export(&form.path("json")?)?,
            FormKind::ImagePath => {
                let path = form.path("img")?;
                let size = self
                    .workspace
                    .current()
                    .ok_or("Choose an image draft.")?
                    .plan
                    .disk()
                    .size_bytes;
                let (resolved, available) = crate::image::check_image_output(&path, size)
                    .map_err(|error| error.to_string())?;
                self.dialog = Some(Dialog::Write {
                    path,
                    resolved,
                    available,
                    size,
                    scroll: 0,
                });
            }
            FormKind::Capacity => {
                self.image_mib = form.fields[0]
                    .value
                    .trim()
                    .parse::<u64>()
                    .ok()
                    .filter(|value| (2..=u64::MAX / MIB).contains(value))
                    .ok_or(
                        "Enter a whole number in MiB of at least 2 that fits in 64 bits as bytes.",
                    )?;
                self.settings();
            }
        }
        self.reset_scroll();
        Ok(())
    }

    fn quit(&mut self) {
        if self.workspace.job.as_ref().is_some_and(|job| job.is_write) {
            self.workspace
                .notify("Wait for the image write to finish before quitting.", true);
        } else {
            let pending = self
                .workspace
                .drives
                .iter()
                .map(|drive| drive.plan.operations().len())
                .sum();
            if pending == 0 {
                self.exit = true;
            } else {
                self.dialog = Some(Dialog::Quit { pending });
            }
        }
    }
}

struct Screen;

impl Screen {
    fn enter() -> io::Result<Self> {
        enable_raw_mode()?;
        let guard = Self;
        execute!(
            io::stdout(),
            EnterAlternateScreen,
            EnableBracketedPaste,
            Hide
        )?;
        Ok(guard)
    }

    fn restore() {
        let _ = execute!(
            io::stdout(),
            DisableBracketedPaste,
            Show,
            LeaveAlternateScreen,
            Show
        );
        let _ = disable_raw_mode();
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        Self::restore();
    }
}

pub(crate) fn run() -> io::Result<()> {
    type PanicHook = dyn Fn(&std::panic::PanicHookInfo<'_>) + Send + Sync;
    let owner = std::thread::current().id();
    let previous: std::sync::Arc<PanicHook> = std::sync::Arc::from(std::panic::take_hook());
    let for_hook = std::sync::Arc::clone(&previous);
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().id() == owner {
            Screen::restore();
        }
        for_hook(info);
    }));
    let result = run_screen();
    std::panic::set_hook(Box::new(move |info| previous(info)));
    result
}

fn run_screen() -> io::Result<()> {
    #[cfg(unix)]
    let signals = ExitSignals::register()?;
    let _screen = Screen::enter()?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    #[cfg(unix)]
    let exit_requested = || signals.requested.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(unix))]
    let exit_requested = || false;
    app_loop(&mut terminal, exit_requested)
}

#[cfg(unix)]
struct ExitSignals {
    requested: std::sync::Arc<std::sync::atomic::AtomicBool>,
    hooks: Vec<signal_hook::SigId>,
}

#[cfg(unix)]
impl ExitSignals {
    fn register() -> io::Result<Self> {
        use signal_hook::consts::signal::{SIGHUP, SIGINT, SIGTERM};
        let mut signals = Self {
            requested: Default::default(),
            hooks: Vec::new(),
        };
        for signal in [SIGHUP, SIGINT, SIGTERM] {
            signals.hooks.push(signal_hook::flag::register(
                signal,
                signals.requested.clone(),
            )?);
        }
        Ok(signals)
    }
}

#[cfg(unix)]
impl Drop for ExitSignals {
    fn drop(&mut self) {
        for hook in self.hooks.drain(..) {
            signal_hook::low_level::unregister(hook);
        }
    }
}

fn app_loop(
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    exit_requested: impl Fn() -> bool,
) -> io::Result<()> {
    let mut app = App::default();
    let mut theme = Theme::load();
    let mut theme_read = Instant::now();
    app.workspace.refresh(|| {});
    while !app.exit && !exit_requested() {
        app.workspace.poll_job();
        if theme_read.elapsed() >= Duration::from_secs(1) {
            theme = Theme::load();
            theme_read = Instant::now();
        }
        terminal.draw(|frame| view::draw(frame, &mut app, &theme))?;
        match event::poll(Duration::from_millis(120)) {
            Ok(true) => app.handle(event::read()?),
            Ok(false) => {}
            Err(error) if error.kind() == io::ErrorKind::Interrupted && exit_requested() => break,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
