use std::io::{Read, Seek};
use std::time::Duration;

use super::*;
use crate::workspace::{JobResult, MIB};
use crate::{Inventory, Operation, Plan};

fn frame(
    app: &mut Desktop,
    ctx: &Context,
    width: f32,
    events: Vec<egui::Event>,
) -> egui::accesskit::TreeUpdate {
    let output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 470.0),
            )),
            events,
            ..Default::default()
        },
        |ui| {
            app.show(ui);
            app.show_dialog(ctx);
            app.settings.show(ctx);
        },
    );
    output
        .platform_output
        .accesskit_update
        .expect("accessibility tree")
}

fn bounds(tree: &egui::accesskit::TreeUpdate, name: &str) -> egui::accesskit::Rect {
    tree.nodes
        .iter()
        .find(|(_, node)| node.label() == Some(name))
        .and_then(|(_, node)| node.bounds())
        .unwrap_or_else(|| panic!("missing widget {name}"))
}

fn click(app: &mut Desktop, ctx: &Context, width: f32, rect: egui::accesskit::Rect) {
    let pos = egui::pos2(
        ((rect.x0 + rect.x1) * 0.5) as f32,
        ((rect.y0 + rect.y1) * 0.5) as f32,
    );
    let press = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(
        app,
        ctx,
        width,
        vec![egui::Event::PointerMoved(pos), press(true)],
    );
    frame(app, ctx, width, vec![press(false)]);
}

#[test]
fn image_editor_controls_fit_supported_widths() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    wiz_ui::configure_product_local(&ctx, PRODUCT);
    let mut app = Desktop::default();
    app.workspace.new_image(128 * MIB).unwrap();
    for width in [590.0, 651.0, 652.0, 849.0, 879.0, 880.0, 1080.0, 1240.0] {
        frame(&mut app, &ctx, width, vec![]);
        let tree = frame(&mut app, &ctx, width, vec![]);
        for label in [
            "New image",
            "Refresh drives",
            "Settings",
            "New partition",
            "Export plan",
            "Write image…",
        ] {
            let rect = bounds(&tree, label);
            assert!(
                rect.x0 >= 0.0 && rect.x1 <= f64::from(width),
                "{label} exceeds width {width}: {rect:?}"
            );
        }
        let refresh = bounds(&tree, "Refresh drives");
        let settings = bounds(&tree, "Settings");
        assert!(refresh.x1 < settings.x0, "header groups overlap at {width}");
    }
}

#[test]
fn rendered_partition_widths_follow_their_byte_ranges() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    wiz_ui::configure_product_local(&ctx, PRODUCT);
    let mut app = Desktop::default();
    app.workspace.new_image(64 * MIB).unwrap();
    let start = app.workspace.current().unwrap().plan.free_extents()[0].start_bytes;
    app.workspace
        .stage(Operation::Create {
            start_bytes: start,
            size_bytes: 16 * MIB,
            name: "Data".into(),
        })
        .unwrap();
    frame(&mut app, &ctx, 1240.0, vec![]);
    let tree = frame(&mut app, &ctx, 1240.0, vec![]);
    let segment = |name| {
        tree.nodes
            .iter()
            .filter(|(_, node)| node.label() == Some(name))
            .filter_map(|(_, node)| node.bounds())
            .find(|rect| rect.y1 - rect.y0 >= 72.0)
            .unwrap_or_else(|| panic!("missing map segment {name}"))
    };
    let data = segment("Data");
    let free = segment("Unallocated");
    let ratio = (data.x1 - data.x0) / (free.x1 - data.x0);
    let expected = 16.0 / (64.0 - 1.0 - (33.0 * 512.0 / MIB as f64));
    assert!(
        (ratio - expected).abs() < 0.01,
        "map ratio {ratio}, expected {expected}"
    );
}

#[test]
fn queue_a_partition_from_the_desktop_and_write_a_real_image() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    wiz_ui::configure_product_local(&ctx, PRODUCT);
    let mut app = Desktop::default();
    app.workspace.new_image(32 * MIB).unwrap();
    let width = 590.0;
    let tree = frame(&mut app, &ctx, width, vec![]);
    click(&mut app, &ctx, width, bounds(&tree, "New partition"));
    assert!(matches!(app.dialog, Some(Dialog::Create { .. })));
    if let Some(Dialog::Create { name, .. }) = &mut app.dialog {
        *name = "Data".into();
    }
    let tree = frame(&mut app, &ctx, width, vec![]);
    click(&mut app, &ctx, width, bounds(&tree, "Queue creation"));
    assert!(app.dialog.is_none(), "dialog error {:?}", app.dialog_error);
    let drive = app.workspace.current().unwrap();
    assert_eq!(drive.plan.operations().len(), 1);
    assert_eq!(drive.plan.disk().partitions[0].name, "Data");

    let tree = frame(&mut app, &ctx, width, vec![]);
    click(&mut app, &ctx, width, bounds(&tree, "Resize boundary"));
    let Some(Dialog::Resize { size, .. }) = &mut app.dialog else {
        panic!("expected a resize dialog");
    };
    *size = dialogs::Size::new(8 * MIB);
    let tree = frame(&mut app, &ctx, width, vec![]);
    click(&mut app, &ctx, width, bounds(&tree, "Queue resize"));
    assert_eq!(
        app.workspace.current().unwrap().plan.disk().partitions[0].size_bytes,
        8 * MIB
    );

    let tree = frame(&mut app, &ctx, width, vec![]);
    click(&mut app, &ctx, width, bounds(&tree, "Delete"));
    let tree = frame(&mut app, &ctx, width, vec![]);
    click(&mut app, &ctx, width, bounds(&tree, "Queue deletion"));
    assert!(
        app.workspace
            .current()
            .unwrap()
            .plan
            .disk()
            .partitions
            .is_empty()
    );
    app.workspace.undo();
    assert_eq!(
        app.workspace.current().unwrap().plan.disk().partitions[0].size_bytes,
        8 * MIB
    );

    let output = tempfile::tempdir().unwrap();
    let path = output.path().join("test.img");
    app.workspace.write_image(path.clone(), || {});
    let result = app
        .workspace
        .job
        .take()
        .unwrap()
        .receiver
        .recv_timeout(Duration::from_secs(30))
        .unwrap();
    assert!(matches!(result, JobResult::Image(Ok(ref written)) if written == &path));
    let mut file = std::fs::File::open(path).unwrap();
    assert_eq!(file.metadata().unwrap().len(), 32 * MIB);
    file.seek(std::io::SeekFrom::Start(512)).unwrap();
    let mut signature = [0; 8];
    file.read_exact(&mut signature).unwrap();
    assert_eq!(&signature, b"EFI PART");
    app.workspace.undo();
    app.workspace.undo();
    assert!(
        app.workspace
            .current()
            .unwrap()
            .plan
            .disk()
            .partitions
            .is_empty()
    );
}

#[test]
fn refresh_preserves_pending_changes_until_the_user_undoes_them() {
    let mut disk = Plan::new_image(64 * MIB).unwrap().disk().clone();
    disk.id = "physical-fixture".into();
    let mut app = Desktop::default();
    app.workspace.replace_inventory(Inventory {
        disks: vec![disk.clone()],
        warnings: vec![],
    });
    let start = app.workspace.current().unwrap().plan.free_extents()[0].start_bytes;
    app.workspace
        .stage(Operation::Create {
            start_bytes: start,
            size_bytes: 8 * MIB,
            name: "Draft".into(),
        })
        .unwrap();
    disk.size_bytes += MIB;
    app.workspace.replace_inventory(Inventory {
        disks: vec![disk.clone()],
        warnings: vec![],
    });
    assert!(app.workspace.current().unwrap().stale());
    assert_eq!(app.workspace.current().unwrap().plan.operations().len(), 1);
    app.workspace.undo();
    let drive = app.workspace.current().unwrap();
    assert!(!drive.stale());
    assert_eq!(drive.plan.disk(), &disk);
}

/// The header's buttons stay apart at every width.
#[test]
fn header_buttons_stay_apart() {
    let ctx = Context::default();
    wiz_ui::configure_product_local(&ctx, PRODUCT);
    let mut app = Desktop::default();
    for width in (590..=1300).step_by(5) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width as f32, 540.0),
            )),
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| app.show(ui));
        let buttons: Vec<egui::Rect> = ctx.viewport(|viewport| {
            let layers = viewport.prev_pass.widgets.layers();
            layers
                .flat_map(|(_, widgets)| widgets)
                .filter(|widget| {
                    widget.sense.senses_click()
                        && !widget.sense.senses_drag()
                        // The edges that resize the window are lower than any button.
                        && widget.rect.height() > 20.0
                        && widget.rect.bottom() < wiz_ui::header::HEIGHT
                })
                .map(|widget| widget.rect)
                .collect()
        });
        assert!(buttons.len() >= 6, "{width}: {buttons:?}");
        for (index, a) in buttons.iter().enumerate() {
            for b in &buttons[index + 1..] {
                let apart = !a.expand(0.9).intersects(b.expand(0.9));
                assert!(apart, "{width}: {a:?} and {b:?}");
            }
        }
    }
}

#[test]
fn a_physical_drive_offers_bootwiz() {
    let mut disk = Plan::new_image(64 * MIB).unwrap().disk().clone();
    disk.id = "physical-fixture".into();
    let ctx = Context::default();
    ctx.enable_accesskit();
    wiz_ui::configure_product_local(&ctx, PRODUCT);
    let mut app = Desktop::default();
    app.workspace.replace_inventory(Inventory {
        disks: vec![disk],
        warnings: vec![],
    });
    for width in [590.0, 849.0, 880.0, 1240.0] {
        frame(&mut app, &ctx, width, vec![]);
        let tree = frame(&mut app, &ctx, width, vec![]);
        let mut last = bounds(&tree, "Make a USB stick");
        assert!(
            last.x0 >= 0.0 && last.x1 <= f64::from(width),
            "{width}: {last:?}"
        );
        for label in ["Export plan", "Undo"] {
            let rect = bounds(&tree, label);
            let apart = rect.x1 <= last.x0
                || rect.x0 >= last.x1
                || rect.y1 <= last.y0
                || rect.y0 >= last.y1;
            assert!(apart, "{width}: {label} {rect:?} and {last:?}");
            last = rect;
        }
    }
}
