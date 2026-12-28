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
