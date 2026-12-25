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
    let pixels: &[u8; 64 * 64 * 4] = include_bytes!("../assets/diskwiz.rgba");
    eframe::run_native(
        "DiskWiz",
        eframe::NativeOptions {
            viewport: wiz_ui::frameless(egui::ViewportBuilder::default())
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
            Ok(Box::new(app))
        }),
    )?;
    Ok(())
}

#[derive(Default)]
struct Desktop {
    workspace: Workspace,
    dialog: Option<Dialog>,
    dialog_error: Option<String>,
    settings: Settings,
}

impl Desktop {
    fn refresh(&mut self, ctx: &Context) {
        let ctx = ctx.clone();
        self.workspace.refresh(move || ctx.request_repaint());
    }

    fn export(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Export DiskWiz plan")
            .add_filter("DiskWiz plan", &["json"])
            .set_file_name("diskwiz-plan.json")
            .save_file()
        else {
            return;
        };
        let path = output_extension(path, "json");
        if let Err(error) = self.workspace.export(&path) {
            self.workspace.notify(error, true);
        }
    }

    fn choose_image_path(&mut self) {
        if !self
            .workspace
            .current()
            .is_some_and(|drive| drive.plan.is_image())
        {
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
            if ctx.input_mut(|input| input.consume_key(command, egui::Key::Comma)) {
                self.settings.open();
            } else if ctx.input_mut(|input| input.consume_key(command, egui::Key::Z)) {
                self.workspace.undo();
            }
        }
        self.show(ui);
        self.show_dialog(&ctx);
        self.settings.show(&ctx);
    }
}
