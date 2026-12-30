mod bootwiz;
mod dialogs;
#[cfg(test)]
mod tests;
mod view;

use eframe::egui::{self, Context, Ui};
use wiz_ui::Product;

use crate::workspace::{Workspace, output_extension};

use self::dialogs::{Dialog, Settings};

const PRODUCT: Product = Product::DiskWiz;

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let sample = sample_mode();
    let pixels: &[u8; 64 * 64 * 4] = include_bytes!("../assets/diskwiz.rgba");
    wiz_ui::start::run(
        "DiskWiz",
        eframe::NativeOptions {
            viewport: wiz_ui::frameless(egui::ViewportBuilder::default())
                .with_icon(egui::IconData {
                    rgba: pixels.to_vec(),
                    width: 64,
                    height: 64,
                })
                .with_app_id("com.batchrouter.DiskWiz")
                .with_title(if sample {
                    "DiskWiz · Sample"
                } else {
                    "DiskWiz"
                })
                .with_inner_size([1240.0, 780.0])
                .with_min_inner_size([590.0, 470.0]),
            ..Default::default()
        },
        Box::new(move |creation| {
            wiz_ui::configure_product(&creation.egui_ctx, PRODUCT);
            let mut app = Desktop::default();
            if sample {
                app.open_sample();
            } else {
                #[cfg(windows)]
                std::thread::spawn(bootwiz::available);
                app.workspace.enable_recovery();
                app.refresh(&creation.egui_ctx);
            }
            Ok(Box::new(app))
        }),
    )?;
    Ok(())
}

#[derive(Default)]
struct Desktop {
    workspace: Workspace,
    sample: bool,
    view: view::ViewState,
    dialog: Option<Dialog>,
    dialog_error: Option<String>,
    settings: Settings,
}

// Keep the interactive preview completely separate from native inventory and drafts.
fn sample_mode() -> bool {
    std::env::var_os("DISKWIZ_SAMPLE").is_some_and(|value| value == "1")
}

impl Desktop {
    fn open_sample(&mut self) {
        use crate::{Inventory, Operation, Plan, workspace::MIB};
        self.sample = true;
        let mut layout = Plan::new_image(512 * MIB).expect("sample GPT layout");
        layout
            .stage(Operation::Create {
                start_bytes: MIB,
                size_bytes: 192 * MIB,
                name: "Photos".into(),
            })
            .expect("sample partition");
        let mut disk = layout.disk().clone();
        disk.id = "sample".into();
        disk.name = "Sample drive".into();
        disk.bus = Some("Sample layout".into());
        disk.partitions[0].id = "photos".into();
        self.workspace.replace_inventory(Inventory {
            disks: vec![disk],
            warnings: Vec::new(),
        });
        self.workspace
            .stage(Operation::Create {
                start_bytes: 193 * MIB,
                size_bytes: 128 * MIB,
                name: "Projects".into(),
            })
            .expect("sample plan");
        self.workspace.notify(
            "Sample layout · Physical drives and saved drafts stay closed.",
            false,
        );
    }

    fn review_changes(&mut self) {
        if self.workspace.job.is_some() || self.dialog.is_some() {
            return;
        }
        match Dialog::review_changes(&self.workspace) {
            Ok(dialog) => self.open_dialog(dialog),
            Err(error) => self.workspace.notify(error, true),
        }
    }

    fn refresh(&mut self, ctx: &Context) {
        if self.sample {
            if self.workspace.current().is_none() {
                self.open_sample();
            }
            return;
        }
        let ctx = ctx.clone();
        self.workspace.refresh(move || ctx.request_repaint());
    }

    fn export(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Export layout and changes")
            .add_filter("DiskWiz layout", &["json"])
            .set_file_name("diskwiz-layout.json")
            .save_file()
        else {
            return;
        };
        let path = output_extension(path, "json");
        if let Err(error) = self.workspace.export(&path) {
            self.workspace.notify(error, true);
        }
    }

    fn choose_open_image(&mut self, ctx: &Context) {
        if self.workspace.job.is_some() {
            return;
        }
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Inspect a disk image read-only")
            .add_filter("Disk images", &["img", "vhdx"])
            .pick_file()
        {
            let ctx = ctx.clone();
            self.workspace
                .open_image(path, move || ctx.request_repaint());
        }
    }

    fn request_close_image(&mut self) {
        let Some(drive) = self.workspace.current() else {
            return;
        };
        let key = drive.key.clone();
        if drive.plan.is_image() {
            self.open_dialog(Dialog::CloseDraft {
                key,
                label: drive.label(),
            });
        } else if drive.is_inspected()
            && let Err(error) = self.workspace.close_image(&key)
        {
            self.workspace.notify(error, true);
        }
    }

    fn choose_image_path(&mut self) {
        let Some(drive) = self
            .workspace
            .current()
            .filter(|drive| drive.plan.is_image())
        else {
            return;
        };
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Choose a new image file for review")
            .add_filter("Disk image", &["img"])
            .set_file_name("diskwiz.img")
            .save_file()
        {
            match Dialog::write_image(drive, output_extension(path, "img")) {
                Ok(dialog) => self.open_dialog(dialog),
                Err(error) => self.workspace.notify(error, true),
            }
        }
    }
}

impl eframe::App for Desktop {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.workspace.poll_job();
        if self.workspace.job.as_ref().is_some_and(|job| job.is_write)
            && ctx.input(|input| input.viewport().close_requested())
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        if self.dialog.is_none() && self.settings.window.is_none() && self.workspace.job.is_none() {
            let command = egui::Modifiers::COMMAND;
            if let Some(summary) = self.workspace.recovery_offer() {
                self.open_dialog(Dialog::Recovery { summary });
            } else if ctx.input_mut(|input| input.consume_key(command, egui::Key::Comma)) {
                self.settings.open();
            } else if ctx.input_mut(|input| input.consume_key(command, egui::Key::O)) {
                self.choose_open_image(&ctx);
            } else if ctx.input_mut(|input| input.consume_key(command, egui::Key::W)) {
                self.request_close_image();
            } else if ctx.input_mut(|input| {
                input.consume_key(command | egui::Modifiers::SHIFT, egui::Key::Z)
                    || input.consume_key(command, egui::Key::Y)
            }) {
                self.workspace.redo();
            } else if ctx.input_mut(|input| input.consume_key(command, egui::Key::Z)) {
                self.workspace.undo();
            }
        }
        self.show(ui);
        self.show_dialog(&ctx);
        self.settings.show(&ctx);
    }
}
