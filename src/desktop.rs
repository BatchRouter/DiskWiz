mod dialogs;
#[cfg(test)]
mod tests;
mod view;

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use diskwiz::{Disk, Inventory, Operation, Plan, create_image, inventory, write_plan};
use eframe::egui::{self, Context, Ui};
use wiz_ui::Product;

use self::dialogs::{Dialog, Settings};
use self::view::{Region, Selection, regions};

const PRODUCT: Product = Product::DiskWiz;
const MIB: u64 = 1 << 20;

fn output_extension(mut path: PathBuf, extension: &str) -> PathBuf {
    if path.extension().is_none() {
        path.set_extension(extension);
    }
    path
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let pixels: &[u8; 64 * 64 * 4] = include_bytes!("../assets/diskwiz.rgba");
    eframe::run_native(
        "DiskWiz",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_icon(egui::IconData {
                    rgba: pixels.to_vec(),
                    width: 64,
                    height: 64,
                })
                .with_app_id("com.batchrouter.DiskWiz")
                .with_title("DiskWiz")
                .with_inner_size([1240.0, 780.0])
                .with_min_inner_size([590.0, 470.0]),
            ..Default::default()
        },
        Box::new(|creation| {
            wiz_ui::configure_product(&creation.egui_ctx, PRODUCT);
            let mut app = Desktop::default();
            app.refresh(&creation.egui_ctx);
            #[cfg(windows)]
            {
                app.window_border = wiz_ui::WindowBorder::install(creation);
            }
            Ok(Box::new(app))
        }),
    )?;
    Ok(())
}

enum JobResult {
    Inventory(Result<Inventory, String>),
    Image(Result<PathBuf, String>),
}

struct Job {
    label: &'static str,
    receiver: Receiver<JobResult>,
    is_write: bool,
}

struct Drive {
    key: String,
    base: Option<Disk>,
    plan: Plan,
    selected: Option<Selection>,
    changed: Option<Disk>,
    disconnected: bool,
}

impl Drive {
    fn new(key: String, base: Option<Disk>, plan: Plan) -> Self {
        let selected = plan
            .disk()
            .partitions
            .first()
            .map(|partition| Selection::Partition(partition.id.clone()))
            .or_else(|| {
                plan.free_extents()
                    .first()
                    .map(|extent| Selection::Free(extent.start_bytes))
            });
        Self {
            key,
            base,
            plan,
            selected,
            changed: None,
            disconnected: false,
        }
    }

    fn physical(disk: Disk) -> Result<Self, String> {
        let plan = Plan::new(disk.clone()).map_err(|error| error.to_string())?;
        Ok(Self::new(disk.id.clone(), Some(disk), plan))
    }

    fn stale(&self) -> bool {
        self.disconnected || self.changed.is_some()
    }

    fn label(&self) -> String {
        if self.plan.is_image() {
            format!("Image {}", self.key.trim_start_matches("image:"))
        } else {
            self.plan.disk().name.clone()
        }
    }

    fn selected_region<'r, 'p>(&self, regions: &'r [Region<'p>]) -> Option<&'r Region<'p>> {
        self.selected
            .as_ref()
            .and_then(|selected| regions.iter().find(|region| &region.selection == selected))
    }
}

struct Notice {
    message: String,
    error: bool,
}

#[derive(Default)]
struct Desktop {
    #[cfg(windows)]
    window_border: Option<wiz_ui::WindowBorder>,
    drives: Vec<Drive>,
    current: Option<String>,
    images: usize,
    warnings: Vec<String>,
    notice: Option<Notice>,
    job: Option<Job>,
    dialog: Option<Dialog>,
    dialog_error: Option<String>,
    settings: Settings,
}

impl Desktop {
    fn current(&self) -> Option<&Drive> {
        self.drives
            .iter()
            .find(|drive| Some(&drive.key) == self.current.as_ref())
    }

    fn current_mut(&mut self) -> Option<&mut Drive> {
        self.drives
            .iter_mut()
            .find(|drive| Some(&drive.key) == self.current.as_ref())
    }

    fn notify(&mut self, message: impl Into<String>, error: bool) {
        self.notice = Some(Notice {
            message: message.into(),
            error,
        });
    }

    fn start_job(
        &mut self,
        ctx: &Context,
        label: &'static str,
        is_write: bool,
        run: impl FnOnce() -> JobResult + Send + 'static,
    ) {
        let (sender, receiver) = mpsc::channel();
        let ctx = ctx.clone();
        match std::thread::Builder::new()
            .name("diskwiz-worker".into())
            .spawn(move || {
                let _ = sender.send(run());
                ctx.request_repaint();
            }) {
            Ok(_) => {
                self.job = Some(Job {
                    label,
                    receiver,
                    is_write,
                })
            }
            Err(error) => self.notify(format!("Could not start {label}: {error}"), true),
        }
    }

    fn refresh(&mut self, ctx: &Context) {
        if self.job.is_none() {
            self.start_job(ctx, "Reading drive inventory", false, || {
                JobResult::Inventory(inventory().map_err(|error| error.to_string()))
            });
        }
    }

    fn poll_job(&mut self) {
        let Some(job) = &self.job else { return };
        let result = match job.receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.job = None;
                self.notify("The drive task ended unexpectedly.", true);
                return;
            }
        };
        self.job = None;
        match result {
            JobResult::Inventory(Ok(inventory)) => self.replace_inventory(inventory),
            JobResult::Image(Ok(path)) => {
                self.notify(format!("Image written to {}", path.display()), false)
            }
            JobResult::Inventory(Err(error)) | JobResult::Image(Err(error)) => {
                self.notify(error, true)
            }
        }
    }

    fn replace_inventory(&mut self, inventory: Inventory) {
        self.warnings = inventory.warnings;
        let mut previous = std::mem::take(&mut self.drives);
        for mut disk in inventory.disks {
            disk.partitions
                .sort_unstable_by_key(|partition| partition.start_bytes);
            let old = previous
                .iter()
                .position(|drive| drive.base.as_ref().is_some_and(|base| base.id == disk.id));
            if let Some(old) = old {
                let mut drive = previous.remove(old);
                if drive.base.as_ref() == Some(&disk) {
                    drive.changed = None;
                    drive.disconnected = false;
                    self.drives.push(drive);
                    continue;
                }
                if !drive.plan.operations().is_empty() {
                    drive.changed = Some(disk);
                    drive.disconnected = false;
                    self.drives.push(drive);
                    continue;
                }
            }
            let id = disk.id.clone();
            match Drive::physical(disk) {
                Ok(drive) => self.drives.push(drive),
                Err(error) => self.warnings.push(format!("{id}: {error}")),
            }
        }
        self.drives
            .extend(previous.into_iter().filter_map(|mut drive| {
                if drive.plan.is_image() {
                    Some(drive)
                } else if !drive.plan.operations().is_empty() {
                    drive.changed = None;
                    drive.disconnected = true;
                    Some(drive)
                } else {
                    None
                }
            }));
        if self.current().is_none() {
            self.current = self.drives.first().map(|drive| drive.key.clone());
        }
    }

    fn new_image(&mut self, size_bytes: u64) -> Result<(), String> {
        let plan = Plan::new_image(size_bytes).map_err(|error| error.to_string())?;
        self.images += 1;
        let key = format!("image:{}", self.images);
        self.current = Some(key.clone());
        self.drives.push(Drive::new(key, None, plan));
        self.notify(
            "Image draft ready. Select unallocated space to add a partition.",
            false,
        );
        Ok(())
    }

    fn stage(&mut self, operation: Operation) -> Result<(), String> {
        let drive = self.current_mut().ok_or("Choose a drive first.")?;
        if drive.stale() {
            return Err(
                "The drive layout changed. Undo the queued operations to load the latest layout."
                    .into(),
            );
        }
        let start = match &operation {
            Operation::Create { start_bytes, .. } => Some(*start_bytes),
            _ => None,
        };
        drive
            .plan
            .stage(operation)
            .map_err(|error| error.to_string())?;
        if let Some(start) = start {
            drive.selected = drive
                .plan
                .disk()
                .partitions
                .iter()
                .find(|partition| partition.start_bytes == start)
                .map(|partition| Selection::Partition(partition.id.clone()));
        }
        let layout = regions(&drive.plan);
        if drive.selected_region(&layout).is_none() {
            drive.selected = layout
                .iter()
                .find(|region| matches!(region.selection, Selection::Free(_)))
                .map(|region| region.selection.clone());
        }
        Ok(())
    }

    fn undo(&mut self) {
        let Some(drive) = self.current_mut() else {
            return;
        };
        if !drive.plan.undo() {
            return;
        }
        if drive.plan.operations().is_empty() {
            if let Some(new_disk) = drive.changed.take() {
                match Drive::physical(new_disk) {
                    Ok(replacement) => *drive = replacement,
                    Err(error) => self.notify(error, true),
                }
                return;
            }
            if drive.disconnected {
                let key = drive.key.clone();
                self.drives.retain(|drive| drive.key != key);
                self.current = self.drives.first().map(|drive| drive.key.clone());
                return;
            }
        }
        let layout = regions(&drive.plan);
        if drive.selected_region(&layout).is_none() {
            drive.selected = layout
                .iter()
                .find(|region| !matches!(region.selection, Selection::Reserved(_)))
                .map(|region| region.selection.clone());
        }
    }

    fn export(&mut self) {
        let Some(drive) = self.current().filter(|drive| !drive.stale()) else {
            return;
        };
        let Some(path) = rfd::FileDialog::new()
            .set_title("Export DiskWiz plan")
            .add_filter("DiskWiz plan", &["json"])
            .set_file_name("diskwiz-plan.json")
            .save_file()
        else {
            return;
        };
        let path = output_extension(path, "json");
        match write_plan(&path, &drive.plan) {
            Ok(()) => self.notify(format!("Plan exported to {}", path.display()), false),
            Err(error) => self.notify(error.to_string(), true),
        }
    }

    fn choose_image_path(&mut self) {
        if !self.current().is_some_and(|drive| drive.plan.is_image()) {
            return;
        }
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Write a new GPT disk image")
            .add_filter("Disk image", &["img"])
            .set_file_name("diskwiz.img")
            .save_file()
        {
            self.open_dialog(Dialog::WriteImage {
                path: output_extension(path, "img"),
            });
        }
    }

    fn write_image(&mut self, ctx: &Context, path: PathBuf) {
        if let Some(drive) = self.current().filter(|drive| drive.plan.is_image()) {
            let plan = drive.plan.clone();
            self.start_job(ctx, "Writing disk image", true, move || {
                let result = create_image(&path, &plan)
                    .map(|()| path)
                    .map_err(|error| error.to_string());
                JobResult::Image(result)
            });
        }
    }
}

impl eframe::App for Desktop {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_job();
        if self.job.as_ref().is_some_and(|job| job.is_write)
            && ctx.input(|input| input.viewport().close_requested())
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        if self.dialog.is_none() && self.settings.window.is_none() && self.job.is_none() {
            let command = egui::Modifiers::COMMAND;
            if ctx.input_mut(|input| input.consume_key(command, egui::Key::Comma)) {
                self.settings.open();
            } else if ctx.input_mut(|input| input.consume_key(command, egui::Key::Z)) {
                self.undo();
            }
        }
        self.show(ui);
        self.show_dialog(&ctx);
        self.settings.show(&ctx);
        #[cfg(windows)]
        if let Some(border) = &mut self.window_border {
            border.update(&ctx);
        }
    }
}
