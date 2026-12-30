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
    frame_at_height(app, ctx, width, 470.0, events)
}

fn frame_at_height(
    app: &mut Desktop,
    ctx: &Context,
    width: f32,
    height: f32,
    events: Vec<egui::Event>,
) -> egui::accesskit::TreeUpdate {
    let output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, height),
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
        .find(|(_, node)| node.label() == Some(name) || node.value() == Some(name))
        .and_then(|(_, node)| node.bounds())
        .unwrap_or_else(|| panic!("missing widget {name}"))
}

fn click(app: &mut Desktop, ctx: &Context, width: f32, rect: egui::accesskit::Rect) {
    click_at_height(app, ctx, width, 470.0, rect);
}

fn click_at_height(
    app: &mut Desktop,
    ctx: &Context,
    width: f32,
    height: f32,
    rect: egui::accesskit::Rect,
) {
    pointer_click(app, ctx, width, height, rect, egui::PointerButton::Primary);
}

fn pointer_click(
    app: &mut Desktop,
    ctx: &Context,
    width: f32,
    height: f32,
    rect: egui::accesskit::Rect,
    button: egui::PointerButton,
) {
    let pos = egui::pos2(
        ((rect.x0 + rect.x1) * 0.5) as f32,
        ((rect.y0 + rect.y1) * 0.5) as f32,
    );
    let press = |pressed| egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame_at_height(
        app,
        ctx,
        width,
        height,
        vec![egui::Event::PointerMoved(pos), press(true)],
    );
    frame_at_height(app, ctx, width, height, vec![press(false)]);
}

fn context_menu(
    app: &mut Desktop,
    ctx: &Context,
    width: f32,
    height: f32,
    rect: egui::accesskit::Rect,
) -> egui::accesskit::TreeUpdate {
    pointer_click(
        app,
        ctx,
        width,
        height,
        rect,
        egui::PointerButton::Secondary,
    );
    // Let the popup measure its contents and settle at the screen edge.
    frame_at_height(app, ctx, width, height, vec![]);
    frame_at_height(app, ctx, width, height, vec![])
}

fn disabled(tree: &egui::accesskit::TreeUpdate, name: &str) -> bool {
    tree.nodes
        .iter()
        .find(|(_, node)| node.label() == Some(name))
        .unwrap_or_else(|| panic!("missing button {name}"))
        .1
        .is_disabled()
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
            "Close draft",
            "Refresh drives",
            "Open image",
            "Settings",
            "New partition",
            "Export changes",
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
        let last_action = bounds(&tree, "Delete");
        assert!(
            last_action.y1 <= bounds(&tree, "Export changes").y0 - 40.0,
            "actions covered at {width}: {last_action:?}"
        );
    }
}

#[test]
fn whole_device_volume_stays_visible_without_image_write_controls() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    wiz_ui::configure_product_local(&ctx, PRODUCT);
    let mut disk = Plan::new_image(16 * MIB).unwrap().disk().clone();
    disk.id = "volume".into();
    disk.table = crate::PartitionTable::Mbr;
    disk.read_only = true;
    disk.partitions.push(crate::Partition {
        id: "p1".into(),
        partition_token: None,
        write_blocked: false,
        name: "Whole volume".into(),
        start_bytes: 0,
        size_bytes: disk.size_bytes,
        filesystem: None,
        mount_points: vec![],
        protected: true,
        protection_reason: None,
    });
    let mut app = Desktop::default();
    app.workspace.replace_inventory(Inventory {
        disks: vec![disk],
        warnings: vec!["Whole-device volume reported by Windows".into()],
    });
    for width in [590.0, 1240.0] {
        frame(&mut app, &ctx, width, vec![]);
        let tree = frame(&mut app, &ctx, width, vec![]);
        let summary = bounds(&tree, "Whole-device volume");
        assert!(summary.x1 <= f64::from(width));
        assert!(!app.workspace.current().unwrap().editable());
        assert!(disabled(&tree, "Review…"));
    }
}

#[test]
fn protected_selection_fits_beside_the_compact_actions() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    wiz_ui::configure_product_local(&ctx, PRODUCT);
    let mut disk = Plan::new_image(64 * MIB).unwrap().disk().clone();
    disk.id = "fixture".into();
    disk.partitions.push(crate::Partition {
        id: "p1".into(),
        partition_token: None,
        write_blocked: false,
        name: "Recovery partition with a long name".into(),
        start_bytes: MIB,
        size_bytes: 32 * MIB,
        filesystem: Some("NTFS".into()),
        mount_points: vec![],
        protected: true,
        protection_reason: None,
    });
    let mut app = Desktop::default();
    app.workspace.replace_inventory(Inventory {
        disks: vec![disk],
        warnings: vec![],
    });
    frame(&mut app, &ctx, 590.0, vec![]);
    let tree = frame(&mut app, &ctx, 590.0, vec![]);
    let status = bounds(&tree, "Protected");
    let action = bounds(&tree, "Delete");
    assert!(status.x0 >= action.x1 && status.x1 <= 590.0);
    assert!(status.y0 >= action.y0 && status.y1 <= action.y1);
}

#[test]
fn wide_editor_keeps_queue_visible_and_selects_from_the_end_of_a_row() {
    for light in [false, true] {
        let ctx = Context::default();
        ctx.enable_accesskit();
        wiz_ui::configure_product_local(&ctx, PRODUCT);
        wiz_ui::theme::apply_look(
            &ctx,
            PRODUCT,
            wiz_ui::Look {
                light,
                ..Default::default()
            },
        );
        let mut app = Desktop::default();
        app.workspace.new_image(512 * MIB).unwrap();
        for (name, size) in [("Workshop", 192), ("Resources", 96)] {
            let start_bytes = app.workspace.current().unwrap().plan.free_extents()[0].start_bytes;
            app.workspace
                .stage(Operation::Create {
                    start_bytes,
                    size_bytes: size * MIB,
                    name: name.into(),
                })
                .unwrap();
        }
        frame_at_height(&mut app, &ctx, 1240.0, 780.0, vec![]);
        let tree = frame_at_height(&mut app, &ctx, 1240.0, 780.0, vec![]);
        let footer = bounds(&tree, "Export changes");
        let queued = bounds(&tree, "Create Resources · 96.0 MiB at 193.0 MiB");
        let table = bounds(&tree, "Partitions");
        let queue = bounds(&tree, "Pending changes");
        assert!(queue.y0 > table.y1);
        assert!((queue.x0 - table.x0).abs() <= 1.0, "left edges differ");
        let table_end = bounds(&tree, "After changes");
        let queue_end = bounds(&tree, "Writes a new file");
        assert!(
            (queue_end.x1 - table_end.x1).abs() <= 1.0,
            "right edges differ"
        );
        assert!(queue_end.x1 < bounds(&tree, "Start sector").x0);
        assert!(
            // Footer inset, the editor's scroll margin and bottom card padding.
            queued.y1 <= footer.y0 - 36.0,
            "queue below footer: {queued:?}, {footer:?}"
        );
        let mut row = bounds(&tree, "Workshop · — · 192.0 MiB at 1.0 MiB · New");
        assert!(row.x1 - row.x0 > 600.0);
        row.x0 = row.x1 - 32.0;
        click_at_height(&mut app, &ctx, 1240.0, 780.0, row);
        let drive = app.workspace.current().unwrap();
        let regions = crate::workspace::regions(&drive.plan);
        assert_eq!(drive.selected_region(&regions).unwrap().label(), "Workshop");
    }
}

#[test]
fn switching_from_an_image_clears_its_notice_and_requires_pending_drive_changes() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    wiz_ui::configure_product_local(&ctx, PRODUCT);
    let mut disk = Plan::new_image(64 * MIB).unwrap().disk().clone();
    disk.id = "fixture".into();
    disk.name = "External".into();
    let mut app = Desktop::default();
    app.workspace.replace_inventory(Inventory {
        disks: vec![disk],
        warnings: vec![],
    });
    app.workspace.new_image(32 * MIB).unwrap();
    frame(&mut app, &ctx, 1240.0, vec![]);
    let tree = frame(&mut app, &ctx, 1240.0, vec![]);
    bounds(&tree, "Image draft");
    assert!(app.workspace.notice.is_some());
    click(
        &mut app,
        &ctx,
        1240.0,
        bounds(&tree, "External\n64.0 MiB · fixture"),
    );
    assert!(app.workspace.notice.is_none());
    let tree = frame(&mut app, &ctx, 1240.0, vec![]);
    bounds(&tree, "Physical drive");
    bounds(&tree, "No pending changes");
    assert!(disabled(&tree, "Review…"));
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

    // Let the compact layout settle after the resize dialog closes.
    frame(&mut app, &ctx, width, vec![]);
    let tree = frame(&mut app, &ctx, width, vec![]);
    let delete = bounds(&tree, "Delete");
    assert!(delete.y0 > bounds(&tree, "Close draft").y1);
    assert!(delete.y1 < bounds(&tree, "Export changes").y0);
    click(&mut app, &ctx, width, delete);
    assert!(matches!(app.dialog, Some(Dialog::Delete { .. })));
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
fn bootwiz_is_in_drive_tools_and_review_requires_changes() {
    let mut disk = Plan::new_image(64 * MIB).unwrap().disk().clone();
    disk.id = "physical-fixture".into();
    disk.name = "External".into();
    let mut app = Desktop::default();
    app.workspace.replace_inventory(Inventory {
        disks: vec![disk],
        warnings: vec![],
    });
    for width in [590.0, 849.0, 880.0, 1240.0] {
        let ctx = Context::default();
        ctx.enable_accesskit();
        wiz_ui::configure_product_local(&ctx, PRODUCT);
        frame(&mut app, &ctx, width, vec![]);
        let tree = frame(&mut app, &ctx, width, vec![]);
        let mut last = bounds(&tree, "Review…");
        assert!(disabled(&tree, "Review…"));
        click(&mut app, &ctx, width, last);
        assert!(app.dialog.is_none() && app.workspace.job.is_none());
        assert!(!tree.nodes.iter().any(|(_, node)| matches!(
            node.label(),
            Some("Close draft" | "Close image" | "Open BootWiz")
        )));
        assert!(
            last.x0 >= 0.0 && last.x1 <= f64::from(width),
            "{width}: {last:?}"
        );
        for label in ["Export changes", "Undo"] {
            let rect = bounds(&tree, label);
            let apart = rect.x1 <= last.x0
                || rect.x0 >= last.x1
                || rect.y1 <= last.y0
                || rect.y0 >= last.y1;
            assert!(apart, "{width}: {label} {rect:?} and {last:?}");
            last = rect;
        }
        let tree = frame(&mut app, &ctx, width, vec![]);
        let menu = if width < 880.0 {
            // The compact chooser exposes drive tools via the dropdown.
            click(&mut app, &ctx, width, bounds(&tree, "Physical drive"));
            frame(&mut app, &ctx, width, vec![]);
            frame(&mut app, &ctx, width, vec![])
        } else {
            // Right-click the actual drive row in the wide inventory.
            context_menu(
                &mut app,
                &ctx,
                width,
                470.0,
                bounds(&tree, "External\n64.0 MiB · physical-fixture"),
            )
        };
        bounds(&menu, "Copy drive ID");
        assert_eq!(disabled(&menu, "Open BootWiz"), !bootwiz::available());
        egui::Popup::close_all(&ctx);
    }
}

#[test]
fn compare_zoom_and_redo_preserve_layout_and_selection() {
    for (width, height) in [(590.0, 470.0), (1240.0, 780.0)] {
        let ctx = Context::default();
        ctx.enable_accesskit();
        wiz_ui::configure_product_local(&ctx, PRODUCT);
        let mut app = Desktop::default();
        app.workspace.new_image(256 * MIB).unwrap();
        app.workspace
            .stage(Operation::Create {
                start_bytes: MIB,
                size_bytes: 512,
                name: "Tiny".into(),
            })
            .unwrap();
        let draw = |app: &mut Desktop| frame_at_height(app, &ctx, width, height, vec![]);
        let press = |app: &mut Desktop, label: &str| {
            let tree = draw(app);
            click_at_height(app, &ctx, width, height, bounds(&tree, label));
            draw(app)
        };
        draw(&mut app);
        let compare = press(&mut app, "Compare");
        assert!(bounds(&compare, "Before").y1 <= bounds(&compare, "After").y0);
        let zoom = press(&mut app, "Expand map");
        bounds(&zoom, "Expanded · not to scale");
        // The compact action bar and the inspector also show "Tiny".
        // Only measure the selectable segment beside the After label.
        let segment = |tree: &egui::accesskit::TreeUpdate| {
            let after = bounds(tree, "After");
            let center = (after.y0 + after.y1) / 2.0;
            tree.nodes
                .iter()
                .filter(|(_, node)| node.label() == Some("Tiny"))
                .filter_map(|(_, node)| node.bounds())
                .find(|rect| rect.y0 <= center && center <= rect.y1)
                .unwrap_or_else(|| panic!("missing Tiny segment in After row at {width}"))
        };
        let tiny = segment(&zoom);
        assert!(
            tiny.x1 - tiny.x0 >= 95.0,
            "expanded segment at {width}: {tiny:?}"
        );
        assert!(bounds(&zoom, "Delete").y1 < bounds(&zoom, "Export changes").y0);
        let before = app.workspace.current().unwrap().plan.disk().clone();
        let tree = press(&mut app, "Undo");
        assert!(
            app.workspace
                .current()
                .unwrap()
                .plan
                .disk()
                .partitions
                .is_empty()
        );
        if height > 700.0 {
            bounds(&tree, "Undone · Create Tiny · 512 B at 1.0 MiB");
        }
        let tree = press(&mut app, "Redo");
        assert_eq!(app.workspace.current().unwrap().plan.disk(), &before);
        bounds(&tree, "After");
        let tree = press(&mut app, "Reset zoom");
        let tiny = segment(&tree);
        assert!(
            tiny.x1 - tiny.x0 < 1.0,
            "scaled segment at {width}: {tiny:?}"
        );
    }
}

#[test]
fn compact_editor_exposes_partition_rows_and_clickable_tiny_markers() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    wiz_ui::configure_product_local(&ctx, PRODUCT);
    let mut app = Desktop::default();
    app.workspace.new_image(256 * MIB).unwrap();
    for (name, start, size) in [("Tiny", MIB, 512), ("Large", MIB + 512, 96 * MIB)] {
        app.workspace
            .stage(Operation::Create {
                start_bytes: start,
                size_bytes: size,
                name: name.into(),
            })
            .unwrap();
    }
    let draw = |app: &mut Desktop| frame(app, &ctx, 590.0, vec![]);
    draw(&mut app);
    let tree = draw(&mut app);
    let row = bounds(&tree, "Tiny · — · 512 B at 1.0 MiB · New");
    let footer = bounds(&tree, "Export changes");
    assert!(row.y1 < footer.y0 - 6.0, "row {row:?} behind {footer:?}");
    let pin = bounds(&tree, "Tiny · 512 B");
    assert!(pin.x1 - pin.x0 >= 18.0);
    click(&mut app, &ctx, 590.0, pin);
    let drive = app.workspace.current().unwrap();
    assert_eq!(
        drive
            .selected_region(&crate::workspace::regions(&drive.plan))
            .unwrap()
            .label(),
        "Tiny"
    );
    let tree = draw(&mut app);
    click(&mut app, &ctx, 590.0, bounds(&tree, "2 pending changes"));
    for _ in 0..30 {
        draw(&mut app);
    }
    let history = bounds(&draw(&mut app), "Pending changes");
    assert!(history.y0 > 52.0 && history.y1 < footer.y0, "{history:?}");
}

#[test]
fn protected_partition_and_obstruction_are_explained_separately() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    wiz_ui::configure_product_local(&ctx, PRODUCT);
    let mut disk = Plan::new_image(128 * MIB).unwrap().disk().clone();
    disk.id = "Physical fixture".into();
    disk.model = Some("Example Model".into());
    disk.media_type = Some("SSD".into());
    disk.bus = Some("NVMe".into());
    for (name, start, protected) in [("Data", 1, false), ("Recovery", 17, true)] {
        disk.partitions.push(crate::Partition {
            id: name.to_owned(),
            partition_token: None,
            write_blocked: false,
            name: name.to_owned(),
            start_bytes: start * MIB,
            size_bytes: 16 * MIB,
            filesystem: Some("NTFS".into()),
            mount_points: vec![],
            protected,
            protection_reason: protected.then(|| "Contains recovery files.".into()),
        });
    }
    let mut app = Desktop::default();
    app.workspace.replace_inventory(Inventory {
        disks: vec![disk],
        warnings: vec![],
    });
    let draw = |app: &mut Desktop| frame_at_height(app, &ctx, 1240.0, 780.0, vec![]);
    draw(&mut app);
    let tree = draw(&mut app);
    bounds(&tree, "Example Model");
    bounds(&tree, "Why can’t I extend?");
    assert!(tree.nodes.iter().any(
        |(_, node)| node.value().or(node.label()).is_some_and(|text| {
            text.contains("Recovery (16.0 MiB) is immediately to the right")
                && text.contains("not adjacent")
        })
    ));
    click_at_height(
        &mut app,
        &ctx,
        1240.0,
        780.0,
        bounds(
            &tree,
            "Recovery · NTFS · 16.0 MiB at 17.0 MiB · Protected · Blocks extension",
        ),
    );
    let tree = draw(&mut app);
    bounds(&tree, "Contains recovery files.");
    assert!(disabled(&tree, "Resize boundary"));
    assert!(!disabled(&tree, "Delete"));
    click_at_height(&mut app, &ctx, 1240.0, 780.0, bounds(&tree, "Delete"));
    assert!(
        matches!(&app.dialog, Some(Dialog::Delete { partition, acknowledged: false }) if partition.id == "Recovery")
    );
    assert!(
        app.workspace
            .current()
            .unwrap()
            .plan
            .operations()
            .is_empty()
    );
}

#[test]
fn opening_an_existing_image_only_exposes_inspection_and_export() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    wiz_ui::configure_product_local(&ctx, PRODUCT);
    let mut app = Desktop::default();
    let output = tempfile::tempdir().unwrap();
    let path = output.path().join("inspect.img");
    let mut plan = Plan::new_image(4 * MIB).unwrap();
    plan.stage(Operation::Create {
        start_bytes: MIB,
        size_bytes: MIB,
        name: "Files".into(),
    })
    .unwrap();
    crate::create_image(&path, &plan).unwrap();
    app.workspace.open_image(path.clone(), || {});
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while app.workspace.job.is_some() {
        assert!(std::time::Instant::now() < deadline);
        app.workspace.poll_job();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(app.workspace.current().unwrap().is_inspected());
    for width in [590.0, 1240.0] {
        frame(&mut app, &ctx, width, vec![]);
        let tree = frame(&mut app, &ctx, width, vec![]);
        let mode = bounds(&tree, "Opened image · Read-only");
        let close = bounds(&tree, "Close image");
        assert!(mode.x1 <= close.x0 && close.x1 <= f64::from(width));
        bounds(&tree, "Export layout");
        assert!(!tree.nodes.iter().any(|(_, node)| matches!(
            node.label(),
            Some(
                "Open BootWiz"
                    | "Write image…"
                    | "New partition"
                    | "Resize boundary"
                    | "Delete"
                    | "Close draft"
                    | "Why can’t I extend?"
            )
        )));
    }
    // The inspector title also says "Files". Target the tall map segment.
    frame_at_height(&mut app, &ctx, 1240.0, 780.0, vec![]);
    let tree = frame_at_height(&mut app, &ctx, 1240.0, 780.0, vec![]);
    let segment = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.label() == Some("Files"))
        .filter_map(|(_, node)| node.bounds())
        .find(|rect| rect.y1 - rect.y0 >= 72.0)
        .expect("Files segment in the read-only map");
    let menu = context_menu(&mut app, &ctx, 1240.0, 780.0, segment);
    bounds(&menu, "Copy details");
    assert!(!menu.nodes.iter().any(|(_, node)| matches!(
        node.label(),
        Some("Delete partition…" | "Resize boundary…" | "New partition…" | "Open BootWiz")
    )));
    egui::Popup::close_all(&ctx);
    let tree = frame_at_height(&mut app, &ctx, 1240.0, 780.0, vec![]);
    click_at_height(&mut app, &ctx, 1240.0, 780.0, bounds(&tree, "Close image"));
    assert!(app.workspace.current().is_none());
    assert!(app.dialog.is_none());
    assert!(path.exists());
}

#[test]
fn close_draft_requests_confirmation_and_leaves_the_plan_intact() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    wiz_ui::configure_product_local(&ctx, PRODUCT);
    for width in [590.0, 1240.0] {
        let mut app = Desktop::default();
        app.workspace.new_image(32 * MIB).unwrap();
        let before = app.workspace.current().unwrap().key.clone();
        frame(&mut app, &ctx, width, vec![]);
        let tree = frame(&mut app, &ctx, width, vec![]);
        click(&mut app, &ctx, width, bounds(&tree, "Close draft"));
        assert!(matches!(app.dialog, Some(Dialog::CloseDraft { ref key, .. }) if key == &before));
        assert_eq!(app.workspace.current().unwrap().key, before);
    }
}

#[test]
fn right_click_free_space_opens_creation_for_the_exact_map_range() {
    for (width, height) in [(590.0, 470.0), (1240.0, 780.0)] {
        let ctx = Context::default();
        ctx.enable_accesskit();
        wiz_ui::configure_product_local(&ctx, PRODUCT);
        let mut app = Desktop::default();
        app.workspace.new_image(256 * MIB).unwrap();
        app.workspace
            .stage(Operation::Create {
                start_bytes: MIB,
                size_bytes: 64 * MIB,
                name: "Existing".into(),
            })
            .unwrap();
        let draw = |app: &mut Desktop| frame_at_height(app, &ctx, width, height, vec![]);
        draw(&mut app);
        let tree = draw(&mut app);
        let menu = context_menu(&mut app, &ctx, width, height, bounds(&tree, "Unallocated"));
        let drive = app.workspace.current().unwrap();
        let free = drive.plan.free_extents()[0];
        assert_eq!(
            drive.selected,
            Some(crate::workspace::Selection::Free(free.start_bytes))
        );
        bounds(&menu, "Copy start sector");
        assert!(
            !menu
                .nodes
                .iter()
                .any(|(_, node)| node.label() == Some("Delete partition…"))
        );
        click_at_height(
            &mut app,
            &ctx,
            width,
            height,
            bounds(&menu, "New partition…"),
        );
        assert!(
            matches!(app.dialog, Some(Dialog::Create {start, extent, ..})
            if start == free.start_bytes && extent == free.size_bytes)
        );
        assert_eq!(app.workspace.current().unwrap().plan.operations().len(), 1);
        assert!(app.workspace.job.is_none());
    }
}

#[test]
fn tiny_marker_context_click_preserves_the_active_member() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    wiz_ui::configure_product_local(&ctx, PRODUCT);
    let mut app = Desktop::default();
    app.workspace.new_image(256 * MIB).unwrap();
    for (name, start, size) in [
        ("A", MIB, 512),
        ("B", MIB + 512, 512),
        ("Large", MIB + 1024, 96 * MIB),
    ] {
        app.workspace
            .stage(Operation::Create {
                start_bytes: start,
                size_bytes: size,
                name: name.into(),
            })
            .unwrap();
    }
    let draw = |app: &mut Desktop| frame(app, &ctx, 590.0, vec![]);
    draw(&mut app);
    let tree = draw(&mut app);
    let pin = bounds(
        &tree,
        "A · 512 B\nB · 512 B\nSelect again to cycle through these partitions.",
    );
    click(&mut app, &ctx, 590.0, pin);
    click(&mut app, &ctx, 590.0, pin);
    let menu = context_menu(&mut app, &ctx, 590.0, 470.0, pin);
    let drive = app.workspace.current().unwrap();
    assert_eq!(
        drive
            .selected_region(&crate::workspace::regions(&drive.plan))
            .unwrap()
            .label(),
        "B"
    );
    click(&mut app, &ctx, 590.0, bounds(&menu, "Resize boundary…"));
    assert!(matches!(&app.dialog, Some(Dialog::Resize {name, ..}) if name == "B"));
    assert_eq!(app.workspace.current().unwrap().plan.operations().len(), 3);
}

#[test]
fn right_click_mounted_row_targets_delete_review_and_locks_selection() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    wiz_ui::configure_product_local(&ctx, PRODUCT);
    let mut app = Desktop::default();
    let mut disk = Plan::new_image(128 * MIB).unwrap().disk().clone();
    disk.id = "fixture".into();
    for (name, start, mounts) in [
        ("Data", 1, vec![]),
        ("Mounted", 17, vec!["/example".into()]),
    ] {
        disk.partitions.push(crate::Partition {
            id: name.into(),
            partition_token: None,
            write_blocked: false,
            name: name.into(),
            start_bytes: start * MIB,
            size_bytes: 16 * MIB,
            filesystem: Some("NTFS".into()),
            mount_points: mounts,
            protected: false,
            protection_reason: None,
        });
    }
    app.workspace.replace_inventory(Inventory {
        disks: vec![disk],
        warnings: vec![],
    });
    let draw = |app: &mut Desktop| frame_at_height(app, &ctx, 1240.0, 780.0, vec![]);
    draw(&mut app);
    let tree = draw(&mut app);
    let row = bounds(
        &tree,
        "Mounted · NTFS · 16.0 MiB at 17.0 MiB · Mounted at /example · Mounted · Blocks extension",
    );
    let menu = context_menu(&mut app, &ctx, 1240.0, 780.0, row);
    assert!(disabled(&menu, "Resize boundary…"));
    assert!(!disabled(&menu, "Delete partition…"));
    click_at_height(
        &mut app,
        &ctx,
        1240.0,
        780.0,
        bounds(&menu, "Delete partition…"),
    );
    assert!(
        matches!(&app.dialog, Some(Dialog::Delete {partition, acknowledged: false}) if partition.id == "Mounted")
    );
    let modal = draw(&mut app);
    assert!(disabled(&modal, "Queue deletion"));
    let locked = context_menu(&mut app, &ctx, 1240.0, 780.0, bounds(&tree, "Data"));
    assert!(
        !locked
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Copy details"))
    );
    let drive = app.workspace.current().unwrap();
    assert_eq!(
        drive.selected,
        Some(crate::workspace::Selection::Partition("Mounted".into()))
    );
    assert!(drive.plan.operations().is_empty() && app.workspace.job.is_none());
}

#[test]
fn physical_review_closes_without_starting_a_write() {
    for (width, height) in [(590.0, 470.0), (1240.0, 780.0)] {
        let ctx = Context::default();
        ctx.enable_accesskit();
        wiz_ui::configure_product_local(&ctx, PRODUCT);
        let mut app = Desktop::default();
        let mut disk = Plan::new_image(128 * MIB).unwrap().disk().clone();
        disk.id = "physical-fixture".into();
        app.workspace.replace_inventory(Inventory {
            disks: vec![disk.clone()],
            warnings: vec![],
        });
        app.workspace
            .stage(Operation::Create {
                start_bytes: MIB,
                size_bytes: 16 * MIB,
                name: "Data".into(),
            })
            .unwrap();
        let draw = |app: &mut Desktop| frame_at_height(app, &ctx, width, height, vec![]);
        draw(&mut app);
        let tree = draw(&mut app);
        assert!(!disabled(&tree, "Review…"));
        click_at_height(&mut app, &ctx, width, height, bounds(&tree, "Review…"));
        assert!(matches!(app.dialog, Some(Dialog::Review(_))));
        let review = draw(&mut app);
        bounds(&review, "Review drive changes");
        bounds(&review, "Done");
        assert!(!review.nodes.iter().any(|(_, node)| matches!(
            node.label(),
            Some("Run changes" | "Restart as administrator")
        )));
        assert!(app.workspace.job.is_none());
        click_at_height(&mut app, &ctx, width, height, bounds(&review, "Done"));
        assert!(app.dialog.is_none() && app.workspace.job.is_none());
        let drive = app.workspace.current().unwrap();
        assert_eq!(drive.plan.original(), &disk);
        assert_eq!(drive.plan.operations().len(), 1);
    }
}

#[test]
fn the_sample_never_offers_to_start_the_usb_writer() {
    for width in [590.0, 1240.0] {
        let ctx = Context::default();
        ctx.enable_accesskit();
        wiz_ui::configure_product_local(&ctx, PRODUCT);
        let mut app = Desktop::default();
        app.open_sample();
        app.refresh(&ctx);
        assert!(app.workspace.job.is_none());
        frame(&mut app, &ctx, width, vec![]);
        let tree = frame(&mut app, &ctx, width, vec![]);
        assert!(
            !tree
                .nodes
                .iter()
                .any(|(_, node)| node.label() == Some("Physical drive"))
        );
        click(&mut app, &ctx, width, bounds(&tree, "Sample layout"));
        frame(&mut app, &ctx, width, vec![]);
        let menu = frame(&mut app, &ctx, width, vec![]);
        bounds(&menu, "Copy drive ID");
        assert!(disabled(&menu, "Open BootWiz"));
    }
}

#[test]
fn sample_uses_an_in_memory_fixture_for_review() {
    let mut app = Desktop::default();
    app.open_sample();
    let drive = app.workspace.current().unwrap();
    assert_eq!(drive.plan.original().id, "sample");
    assert_eq!(drive.plan.original().partitions.len(), 1);
    assert_eq!(drive.plan.disk().partitions.len(), 2);
    assert!(app.workspace.job.is_none());
    app.review_changes();
    assert!(matches!(app.dialog, Some(Dialog::Review(_))));
}
