use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use unicode_width::UnicodeWidthStr;

use crate::Operation;
use crate::workspace::{MIB, output_extension};

use super::App;

pub(super) struct Input {
    pub(super) label: &'static str,
    pub(super) value: String,
    cursor: usize,
}

impl Input {
    pub(super) fn new(label: &'static str, text: impl Into<String>) -> Self {
        let value = text.into();
        let cursor = value.len();
        Self {
            label,
            value,
            cursor,
        }
    }

    pub(super) fn size(label: &'static str, bytes: u64) -> Self {
        for (unit, multiplier) in [("GiB", 1024 * MIB), ("MiB", MIB), ("bytes", 1)] {
            if bytes.is_multiple_of(multiplier) {
                return Self::new(label, format!("{} {unit}", bytes / multiplier));
            }
        }
        unreachable!("all byte counts are divisible by 1");
    }

    pub(super) fn parse_size(&self) -> Result<u64, String> {
        let text = self.value.trim();
        let end = text
            .find(|ch: char| !ch.is_ascii_digit())
            .unwrap_or(text.len());
        let multiplier = match text[end..].trim().to_ascii_lowercase().as_str() {
            "" | "b" | "bytes" => 1,
            "mib" => MIB,
            "gib" => 1024 * MIB,
            _ => 0,
        };
        text[..end]
            .parse::<u64>()
            .ok()
            .and_then(|value| value.checked_mul(multiplier))
            .filter(|value| *value > 0)
            .ok_or_else(|| "Enter a positive whole size in bytes, MiB or GiB.".into())
    }

    fn key(&mut self, key: KeyEvent) {
        let left = self.value[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(self.cursor, |(pos, _)| pos);
        let right = self.value[self.cursor..]
            .chars()
            .next()
            .map_or(self.cursor, |ch| self.cursor + ch.len_utf8());
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('u') => {
                    self.value.clear();
                    self.cursor = 0;
                }
                KeyCode::Char('a') => self.cursor = 0,
                KeyCode::Char('e') => self.cursor = self.value.len(),
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::ALT) => {
                let mut encoded = [0; 4];
                self.paste(ch.encode_utf8(&mut encoded));
            }
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.value.len(),
            KeyCode::Left => self.cursor = left,
            KeyCode::Right => self.cursor = right,
            KeyCode::Backspace => {
                self.value.drain(left..self.cursor);
                self.cursor = left;
            }
            KeyCode::Delete => {
                self.value.drain(self.cursor..right);
            }
            _ => {}
        }
    }

    pub(super) fn paste(&mut self, value: &str) {
        let mut inserted = String::new();
        for ch in value.chars().filter(|ch| !ch.is_control()) {
            if inserted.len() + self.value.len() + ch.len_utf8() > 131_068 {
                break;
            }
            inserted.push(ch);
        }
        self.value.insert_str(self.cursor, &inserted);
        self.cursor += inserted.len();
    }

    pub(super) fn visible(&self, width: u16) -> (String, u16) {
        let prefix = crate::cli::terminal_text(&self.value[..self.cursor]);
        let suffix = crate::cli::terminal_text(&self.value[self.cursor..]);
        let mut start = prefix.len();
        let mut used = 0;
        for (pos, ch) in prefix.char_indices().rev() {
            let ch_width = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
            if used + ch_width >= usize::from(width) {
                break;
            }
            used += ch_width;
            start = pos;
        }
        let prefix = &prefix[start..];
        (format!("{prefix}{suffix}"), prefix.width() as u16)
    }
}

pub(super) enum FormKind {
    Open,
    NewImage,
    Create {
        start: u64,
        extent: u64,
    },
    Resize {
        id: String,
        name: String,
        size: u64,
        maximum: u64,
    },
    Export,
    ImagePath,
    Capacity,
}

pub(super) struct Form {
    pub(super) kind: FormKind,
    pub(super) fields: Vec<Input>,
    pub(super) focus: usize,
    pub(super) error: Option<String>,
}

impl Form {
    pub(super) fn new(kind: FormKind, fields: Vec<Input>) -> Self {
        Self {
            kind,
            fields,
            focus: 0,
            error: None,
        }
    }

    pub(super) fn path(&self, extension: &str) -> Result<PathBuf, String> {
        let path = &self.fields[0].value;
        if path.trim().is_empty() {
            return Err("Enter a new output file path.".into());
        }
        Ok(output_extension(PathBuf::from(path), extension))
    }
}

pub(super) enum Dialog {
    Form(Form),
    Delete {
        id: String,
        name: String,
        size: u64,
        scroll: usize,
    },
    Write {
        path: PathBuf,
        resolved: PathBuf,
        available: u64,
        size: u64,
        scroll: usize,
    },
    Quit {
        pending: usize,
    },
    Settings {
        search: Input,
        focus: usize,
        error: Option<String>,
    },
    Help {
        scroll: usize,
    },
    Notes {
        scroll: usize,
    },
    Status {
        scroll: usize,
    },
}

const SETTINGS: &[(&str, &str)] = &[
    ("Show partition labels", "display map labels regions names"),
    ("New image capacity", "gpt default size new disk images"),
];

pub(super) fn filtered_settings(query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    SETTINGS
        .iter()
        .enumerate()
        .filter(|(_, (name, terms))| {
            let name = name.to_lowercase();
            query
                .split_whitespace()
                .all(|word| name.contains(word) || terms.contains(word))
        })
        .map(|(index, _)| index)
        .collect()
}

impl Dialog {
    pub(super) fn paste(&mut self, value: &str) {
        match self {
            Self::Form(form) => form.fields[form.focus].paste(value),
            Self::Settings { search, focus, .. } if *focus == 0 => search.paste(value),
            _ => {}
        }
    }

    pub(super) fn key(&mut self, key: KeyEvent, app: &mut App) -> bool {
        if key.code == KeyCode::Esc {
            if let Self::Form(Form {
                kind: FormKind::Capacity,
                ..
            }) = self
            {
                app.settings();
            }
            return true;
        }

        match self {
            Self::Form(form) => match key.code {
                KeyCode::Tab | KeyCode::Down => form.focus = (form.focus + 1) % form.fields.len(),
                KeyCode::BackTab | KeyCode::Up => {
                    form.focus = (form.focus + form.fields.len() - 1) % form.fields.len();
                }
                KeyCode::Enter if key.kind == KeyEventKind::Press => match app.submit(form) {
                    Ok(()) => return true,
                    Err(error) => form.error = Some(error),
                },
                _ => form.fields[form.focus].key(key),
            },
            Self::Help { scroll } | Self::Notes { scroll } | Self::Status { scroll } => {
                if key.code == KeyCode::Char('q') {
                    return true;
                }
                move_scroll(scroll, key.code);
            }
            Self::Settings {
                search,
                focus,
                error,
            } => {
                if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('f') {
                    *focus = 0;
                } else {
                    let entries = filtered_settings(&search.value);
                    let count = entries.len() + 1;
                    match key.code {
                        KeyCode::Tab | KeyCode::Down => *focus = (*focus + 1) % count,
                        KeyCode::BackTab | KeyCode::Up => *focus = (*focus + count - 1) % count,
                        KeyCode::Enter | KeyCode::Char(' ') if *focus > 0 => {
                            if key.kind == KeyEventKind::Press {
                                match entries.get(*focus - 1) {
                                    Some(0) => app.labels = !app.labels,
                                    Some(1) => {
                                        app.form(
                                            FormKind::Capacity,
                                            vec![Input::new(
                                                "Capacity (MiB)",
                                                app.image_mib.to_string(),
                                            )],
                                        );
                                        return true;
                                    }
                                    _ => *error = Some("Choose an available setting.".into()),
                                }
                            }
                        }
                        KeyCode::Enter => *focus = usize::from(!entries.is_empty()),
                        _ if *focus == 0 => search.key(key),
                        _ => {}
                    }
                }
            }
            Self::Delete { id, .. } if confirm(key) => {
                if let Err(error) = app.workspace.stage(Operation::Delete {
                    partition_id: id.clone(),
                }) {
                    app.workspace.notify(error, true);
                } else {
                    app.reset_scroll();
                }
                return true;
            }
            Self::Write { path, resolved, .. } if confirm(key) => {
                app.workspace
                    .write_reviewed_image(path.clone(), resolved.clone(), || {});
                return true;
            }
            Self::Quit { .. } if confirm(key) => {
                app.exit = true;
                return true;
            }
            Self::Delete { .. } | Self::Write { .. } | Self::Quit { .. }
                if key.code == KeyCode::Char('n') =>
            {
                return true;
            }
            Self::Delete { scroll, .. } | Self::Write { scroll, .. } => {
                move_scroll(scroll, key.code);
            }
            _ => {}
        }
        false
    }
}

fn move_scroll(scroll: &mut usize, key: KeyCode) {
    *scroll = match key {
        KeyCode::Up => scroll.saturating_sub(1),
        KeyCode::Down => scroll.saturating_add(1),
        KeyCode::PageUp => scroll.saturating_sub(10),
        KeyCode::PageDown => scroll.saturating_add(10),
        KeyCode::Home => 0,
        KeyCode::End => usize::MAX,
        _ => *scroll,
    };
}

fn confirm(key: KeyEvent) -> bool {
    key.kind == KeyEventKind::Press
        && key.code == KeyCode::Char('y')
        && !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
}
