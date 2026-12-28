use super::*;
use crate::desktop::PRODUCT;
use crate::workspace::JobResult;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, accesskit, vec2};
use std::time::Duration;

fn context(light: bool) -> Context {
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
    ctx
}

fn frame(app: &mut Desktop, ctx: &Context, events: Vec<Event>) -> accesskit::TreeUpdate {
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(590.0, 470.0))),
            events,
            ..Default::default()
        },
        |_| app.show_dialog(ctx),
    )
    .platform_output
    .accesskit_update
    .unwrap()
}

fn open(app: &mut Desktop, ctx: &Context, dialog: Dialog) -> accesskit::TreeUpdate {
    app.open_dialog(dialog);
    for _ in 0..3 {
        frame(app, ctx, vec![]);
    }
    frame(app, ctx, vec![])
}

fn review(app: &mut Desktop, ctx: &Context, path: PathBuf) -> accesskit::TreeUpdate {
    let dialog = Dialog::write_image(app.workspace.current().unwrap(), path).unwrap();
    open(app, ctx, dialog)
}

fn bounds(tree: &accesskit::TreeUpdate, text: &str) -> accesskit::Rect {
    tree.nodes
        .iter()
        .find_map(|(_, node)| {
            (node.label() == Some(text) || node.value() == Some(text))
                .then(|| node.bounds())
                .flatten()
        })
        .unwrap_or_else(|| panic!("Missing {text}"))
}

fn click(app: &mut Desktop, ctx: &Context, button: accesskit::Rect) {
    let pos = Pos2::new(
        ((button.x0 + button.x1) * 0.5) as f32,
        ((button.y0 + button.y1) * 0.5) as f32,
    );
    let press = |pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(app, ctx, vec![Event::PointerMoved(pos), press(true)]);
    frame(app, ctx, vec![press(false)]);
}

fn press(app: &mut Desktop, ctx: &Context, key: Key) {
    frame(
        app,
        ctx,
        vec![Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
}

#[test]
fn preview_keeps_the_start_and_supports_sector_steps_and_exact_end() {
    for light in [false, true] {
        let ctx = context(light);
        let mut app = Desktop::default();
        app.workspace.new_image(64 * MIB).unwrap();
        let maximum = app.workspace.current().unwrap().plan.free_extents()[0].size_bytes;
        app.workspace
            .stage(Operation::Create {
                start_bytes: MIB,
                size_bytes: 16 * MIB,
                name: "Archive".into(),
            })
            .unwrap();
        let id = app.workspace.current().unwrap().plan.disk().partitions[0]
            .id
            .clone();
        let tree = open(
            &mut app,
            &ctx,
            Dialog::resize(id, "Archive".into(), 16 * MIB, maximum),
        );
        let bar = bounds(&tree, "Partition size in bytes");
        assert!(bar.x0 >= 0.0 && bar.x1 <= 590.0 && bar.y0 >= 0.0 && bar.y1 <= 470.0);
        click(&mut app, &ctx, bar);
        let current = |app: &Desktop| match &app.dialog {
            Some(Dialog::Resize { size, .. }) => size.parse().unwrap(),
            _ => panic!("Preview must not submit a resize"),
        };
        assert_eq!(current(&app), 31 * MIB);
        frame(&mut app, &ctx, vec![]);
        press(&mut app, &ctx, Key::End);
        assert_eq!(current(&app), maximum);
        press(&mut app, &ctx, Key::ArrowLeft);
        assert_eq!(current(&app), maximum - 512);
        press(&mut app, &ctx, Key::Home);
        assert_eq!(current(&app), 512);
        press(&mut app, &ctx, Key::ArrowRight);
        assert_eq!(current(&app), 1024);
        let tree = frame(&mut app, &ctx, vec![]);
        bounds(&tree, "Sectors 2048–2049  ·  512 bytes per sector");
        let plan = &app.workspace.current().unwrap().plan;
        assert_eq!(plan.operations().len(), 1);
        assert_eq!(plan.disk().partitions[0].size_bytes, 16 * MIB);
        click(&mut app, &ctx, bounds(&tree, "Queue resize"));
        let part = &app.workspace.current().unwrap().plan.disk().partitions[0];
        assert_eq!((part.start_bytes, part.size_bytes), (MIB, 1024));
    }
}

#[test]
fn wide_creation_uses_the_physical_fixture_sector_size() {
    let mut disk = crate::Plan::new_image(64 * MIB).unwrap().disk().clone();
    disk.logical_sector_size = 4096;
    for light in [false, true] {
        let ctx = context(light);
        let mut app = Desktop::default();
        app.workspace.replace_inventory(crate::Inventory {
            disks: vec![disk.clone()],
            warnings: vec![],
        });
        let drive = app.workspace.current().unwrap();
        let extent = drive.plan.free_extents()[0];
        assert!(
            Size::new(512)
                .partition_bytes(Some(drive), extent.size_bytes)
                .is_err()
        );
        app.open_dialog(Dialog::create(extent.start_bytes, extent.size_bytes));
        let mut render = || {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1240.0, 780.0))),
                    ..Default::default()
                },
                |_| app.show_dialog(&ctx),
            )
            .platform_output
            .accesskit_update
            .unwrap()
        };
        for _ in 0..3 {
            render();
        }
        let tree = render();
        let bar = tree
            .nodes
            .iter()
            .find(|(_, node)| node.role() == accesskit::Role::Slider)
            .unwrap();
        assert_eq!(bar.1.numeric_value_step(), Some(4096.0));
        assert_eq!(bar.1.max_numeric_value(), Some(extent.size_bytes as f64));
        for label in [
            "Use max",
            "Partition size in bytes",
            "Queue creation",
            "Cancel",
        ] {
            let rect = bounds(&tree, label);
            assert!(rect.x0 >= 0.0 && rect.x1 <= 1240.0 && rect.y0 >= 0.0 && rect.y1 <= 780.0);
        }
    }
}

#[test]
fn invalid_sizes_cannot_be_queued_even_on_direct_submission() {
    let ctx = context(false);
    let mut app = Desktop::default();
    app.workspace.new_image(32 * MIB).unwrap();
    for value in [0, 511, MIB + 1, 17 * MIB, u64::MAX] {
        let dialog = Dialog::Create {
            name: String::new(),
            start: MIB,
            extent: 16 * MIB,
            size: Size::new(value),
        };
        assert!(!dialog.ready(app.workspace.current()));
        assert!(dialog.submit(&mut app, &ctx).is_err());
    }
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
fn recovery_defaults_to_later_and_discard_requires_a_second_action() {
    for light in [false, true] {
        for confirm in [false, true] {
            for key in [Key::Escape, Key::Enter] {
                let ctx = context(light);
                let mut app = Desktop::default();
                let tree = open(
                    &mut app,
                    &ctx,
                    Dialog::Recovery {
                        summary: "1 image draft".into(),
                    },
                );
                bounds(&tree, "Restore");
                bounds(&tree, "Later");
                bounds(
                    &tree,
                    "Later keeps these drafts and pauses autosave for this session.",
                );
                if confirm {
                    click(&mut app, &ctx, bounds(&tree, "Discard…"));
                    assert!(matches!(app.dialog, Some(Dialog::DiscardRecovery { .. })));
                    for _ in 0..3 {
                        frame(&mut app, &ctx, vec![]);
                    }
                    bounds(&frame(&mut app, &ctx, vec![]), "Discard drafts");
                }
                press(&mut app, &ctx, key);
                assert!(app.dialog.is_none(), "confirm={confirm} key={key:?}");
                assert!(app.dialog_error.is_none());
                assert!(app.workspace.job.is_none());
                assert!(app.workspace.current().is_none());
            }
        }
    }
}

fn launch_with_recovery(dir: &tempfile::TempDir) -> Desktop {
    let path = dir.path();
    #[cfg(unix)]
    let path = &path.canonicalize().unwrap();
    let mut app = Desktop::default();
    app.workspace.enable_test_recovery(path);
    app
}

#[test]
fn closing_a_draft_requires_confirmation_and_preserves_existing_files() {
    let dir = tempfile::tempdir().unwrap();
    let existing = dir.path().join("existing.img");
    std::fs::write(&existing, b"keep").unwrap();
    {
        let mut app = launch_with_recovery(&dir);
        app.workspace.new_image(32 * MIB).unwrap();
        app.workspace
            .stage(Operation::Create {
                start_bytes: MIB,
                size_bytes: 8 * MIB,
                name: "Archive".into(),
            })
            .unwrap();
    }
    for key in [Some(Key::Enter), Some(Key::Escape), None] {
        let ctx = context(key.is_some());
        let mut app = launch_with_recovery(&dir);
        app.workspace.restore_drafts().unwrap();
        let drive = app.workspace.current().unwrap();
        assert_eq!(drive.plan.operations().len(), 1);
        let dialog = Dialog::CloseDraft {
            key: drive.key.clone(),
            label: drive.label(),
        };
        let tree = open(&mut app, &ctx, dialog);
        bounds(&tree, "Cancel");
        if let Some(key) = key {
            press(&mut app, &ctx, key);
            assert_eq!(app.workspace.current().unwrap().plan.operations().len(), 1);
        } else {
            click(&mut app, &ctx, bounds(&tree, "Close draft"));
            assert!(app.workspace.current().is_none());
        }
        assert!(app.dialog.is_none());
        assert!(app.workspace.job.is_none());
    }
    assert!(
        launch_with_recovery(&dir)
            .workspace
            .recovery_offer()
            .is_none()
    );
    assert_eq!(std::fs::read(existing).unwrap(), b"keep");
}

#[test]
fn recovery_preserves_the_saved_draft_until_confirmed_discard() {
    let dir = tempfile::tempdir().unwrap();
    {
        let mut app = launch_with_recovery(&dir);
        app.workspace.new_image(32 * MIB).unwrap();
    }
    for action in ["Later", "Restore", "Discard…"] {
        let ctx = context(false);
        let mut app = launch_with_recovery(&dir);
        let summary = app.workspace.recovery_offer().unwrap();
        let tree = open(&mut app, &ctx, Dialog::Recovery { summary });
        click(&mut app, &ctx, bounds(&tree, action));
        if action == "Discard…" {
            assert!(app.workspace.recovery_offer().is_some());
            for _ in 0..3 {
                frame(&mut app, &ctx, vec![]);
            }
            let tree = frame(&mut app, &ctx, vec![]);
            click(&mut app, &ctx, bounds(&tree, "Discard drafts"));
        }
        assert!(app.dialog.is_none());
        assert_eq!(app.workspace.current().is_some(), action == "Restore");
        assert!(app.workspace.job.is_none());
    }
    assert!(
        launch_with_recovery(&dir)
            .workspace
            .recovery_offer()
            .is_none()
    );
}

#[test]
fn use_max_keeps_the_exact_sector_boundary_and_cancel_leaves_the_plan_alone() {
    let ctx = context(true);
    let mut app = Desktop::default();
    app.workspace.new_image(32 * MIB).unwrap();
    let extent = app.workspace.current().unwrap().plan.free_extents()[0];
    assert!(!extent.size_bytes.is_multiple_of(MIB));
    let tree = open(
        &mut app,
        &ctx,
        Dialog::create(extent.start_bytes, extent.size_bytes),
    );
    let button = bounds(&tree, "Use max");
    assert!(button.x1 <= 590.0 && button.y1 <= 470.0);
    click(&mut app, &ctx, button);
    let Some(Dialog::Create { size, .. }) = &app.dialog else {
        panic!("Expected an open creation dialog");
    };
    assert_eq!(size.parse().unwrap(), extent.size_bytes);
    let tree = frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, bounds(&tree, "Cancel"));
    assert!(app.dialog.is_none());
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
fn review_wraps_the_actual_path_and_defaults_to_cancel_in_both_themes() {
    let output = tempfile::tempdir().unwrap();
    let path = output.path().join(format!("{}.img", "longname".repeat(16)));
    for light in [false, true] {
        for key in [Key::Enter, Key::Escape] {
            let ctx = context(light);
            let mut app = Desktop::default();
            app.workspace.new_image(32 * MIB).unwrap();
            let tree = review(&mut app, &ctx, path.clone());
            let destination = bounds(&tree, &path.display().to_string());
            assert!(destination.y1 - destination.y0 > 25.0, "{destination:?}");
            let Some(Dialog::WriteImage(review)) = &app.dialog else {
                panic!("Expected a review before writing");
            };
            assert!(review.available >= review.layout.size_bytes);
            assert_eq!(review.usable, 31 * MIB - 33 * 512);
            bounds(
                &tree,
                &format!(
                    "Usable for partitions  ·  {}   /   Free at destination  ·  {}",
                    bytes(review.usable),
                    bytes(review.available)
                ),
            );
            bounds(
                &tree,
                "GPT verification is automatic. Existing files are never replaced.",
            );
            for rect in [
                destination,
                bounds(&tree, "Image 1 · GPT · No partitions"),
                bounds(&tree, "Image size  ·  32.0 MiB (33554432 bytes)"),
                bounds(&tree, "Cancel"),
                bounds(&tree, "Write new image"),
            ] {
                assert!(
                    rect.x0 >= 0.0 && rect.x1 <= 590.0 && rect.y0 >= 0.0 && rect.y1 <= 470.0,
                    "{rect:?}"
                );
            }
            frame(
                &mut app,
                &ctx,
                vec![Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
            );
            assert!(app.dialog.is_none());
            assert!(app.workspace.job.is_none());
            assert!(!path.exists());
        }
    }
}

#[test]
fn compact_review_pages_partitions_without_hiding_destination_or_warnings() {
    let output = tempfile::tempdir().unwrap();
    // Reproduce a long temporary path and a different canonical destination
    // on every platform, including runners that do not use a /private alias.
    let nested = output.path().join("temporary-directory");
    std::fs::create_dir(&nested).unwrap();
    let path = nested.join("..").join("partition-layout-for-review.img");
    for light in [false, true] {
        let ctx = context(light);
        let mut app = Desktop::default();
        app.workspace.new_image(32 * MIB).unwrap();
        for (index, name) in ["Boot", "Data", ""].iter().enumerate() {
            app.workspace
                .stage(Operation::Create {
                    start_bytes: MIB + index as u64 * 8 * MIB,
                    size_bytes: (index as u64 + 1) * MIB,
                    name: (*name).into(),
                })
                .unwrap();
        }
        let tree = review(&mut app, &ctx, path.clone());
        let check = |tree: &accesskit::TreeUpdate, last: &str| {
            let destination = bounds(tree, &path.display().to_string());
            let guarantee = bounds(
                tree,
                "GPT verification is automatic. Existing files are never replaced.",
            );
            let warning = bounds(
                tree,
                "No filesystems or data are copied. Physical drives stay unchanged.",
            );
            let row = bounds(tree, last);
            let write = bounds(tree, "Write new image");
            assert!(destination.y0 >= 0.0 && destination.y1 <= guarantee.y0);
            assert!(guarantee.y1 <= warning.y0 && warning.y1 <= row.y0);
            assert!(
                row.y1 <= write.y0 && write.y1 <= 470.0,
                "row {row:?}, write {write:?}"
            );
        };
        bounds(&tree, "1.  Boot  ·  1.0 MiB");
        check(&tree, "2.  Data  ·  2.0 MiB");
        click(&mut app, &ctx, bounds(&tree, "Next"));
        let tree = frame(&mut app, &ctx, vec![]);
        check(&tree, "3.  Unnamed partition  ·  3.0 MiB");
        click(&mut app, &ctx, bounds(&tree, "Previous"));
        let tree = frame(&mut app, &ctx, vec![]);
        check(&tree, "2.  Data  ·  2.0 MiB");
        assert!(app.workspace.job.is_none());
        assert!(!path.exists());
    }
}

#[test]
fn review_shows_a_distinct_resolved_destination_without_the_windows_prefix() {
    let output = tempfile::tempdir().unwrap();
    let nested = output.path().join("nested");
    std::fs::create_dir(&nested).unwrap();
    let path = nested.join("..").join("review.img");
    let ctx = context(false);
    let mut app = Desktop::default();
    app.workspace.new_image(32 * MIB).unwrap();
    let tree = review(&mut app, &ctx, path.clone());
    bounds(&tree, &path.display().to_string());
    bounds(&tree, "Resolved destination");
    let resolved = output.path().canonicalize().unwrap().join("review.img");
    let displayed = resolved.display().to_string();
    #[cfg(windows)]
    let displayed = displayed.strip_prefix(r"\\?\").unwrap().to_owned();
    bounds(&tree, &displayed);
    assert!(!resolved.exists());
}

#[test]
fn review_rejects_an_existing_name_a_changed_layout_and_an_identical_second_draft() {
    let output = tempfile::tempdir().unwrap();
    let path = output.path().join("draft.img");
    let mut app = Desktop::default();
    app.workspace.new_image(32 * MIB).unwrap();
    let dialog = Dialog::write_image(app.workspace.current().unwrap(), path.clone()).unwrap();
    let ctx = context(false);
    app.workspace
        .stage(Operation::Create {
            start_bytes: MIB,
            size_bytes: MIB,
            name: "Data".into(),
        })
        .unwrap();
    assert!(dialog.submit(&mut app, &ctx).is_err());
    app.workspace.new_image(32 * MIB).unwrap();
    assert!(dialog.submit(&mut app, &ctx).is_err());
    assert!(app.workspace.job.is_none());
    assert!(!path.exists());

    std::fs::write(&path, "original").unwrap();
    assert!(Dialog::write_image(app.workspace.current().unwrap(), path.clone()).is_err());
    assert_eq!(std::fs::read(path).unwrap(), b"original");
}

#[test]
fn explicit_write_creates_the_reviewed_image() {
    let output = tempfile::tempdir().unwrap();
    let path = output.path().join("review.img");
    let ctx = context(false);
    let mut app = Desktop::default();
    app.workspace.new_image(2 * MIB).unwrap();
    app.workspace
        .stage(Operation::Create {
            start_bytes: MIB,
            size_bytes: MIB / 2,
            name: "Data".into(),
        })
        .unwrap();
    let tree = review(&mut app, &ctx, path.clone());
    bounds(&tree, "Image 1 · GPT · 1 partition");
    assert!(!path.exists());
    click(&mut app, &ctx, bounds(&tree, "Write new image"));
    assert!(app.dialog.is_none());
    let result = app
        .workspace
        .job
        .take()
        .unwrap()
        .receiver
        .recv_timeout(Duration::from_secs(30))
        .unwrap();
    assert!(matches!(result, JobResult::Image(Ok(written)) if written == path));
    assert_eq!(std::fs::metadata(path).unwrap().len(), 2 * MIB);
}
