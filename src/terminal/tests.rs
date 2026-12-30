use std::io::{Read, Seek, SeekFrom};
use std::time::Duration;

use ratatui::backend::TestBackend;

use crate::workspace::JobResult;
use crate::{Inventory, Partition, Plan};

use super::*;

fn key(app: &mut App, code: KeyCode) {
    app.handle(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)));
}

fn press(app: &mut App, ch: char) {
    key(app, KeyCode::Char(ch));
}

fn field(app: &mut App, value: &str) {
    app.handle(Event::Key(KeyEvent::new(
        KeyCode::Char('u'),
        KeyModifiers::CONTROL,
    )));
    app.handle(Event::Paste(value.to_owned()));
}

fn render(app: &mut App, width: u16, height: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
    term.draw(|frame| view::draw(frame, app, &Theme::default()))
        .unwrap();
    term.backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect()
}

#[test]
fn editor_uses_the_same_plan_to_export_and_write_a_real_image() {
    let mut app = App::default();
    let fixture = tempfile::tempdir().unwrap();
    let json = fixture.path().join("my plan");
    let image = fixture.path().join("my disk");
    press(&mut app, 'n');
    field(&mut app, "32 MiB");
    key(&mut app, KeyCode::Enter);
    assert!(app.workspace.current().unwrap().plan.is_image());

    press(&mut app, 'c');
    field(&mut app, "Data");
    key(&mut app, KeyCode::Tab);
    field(&mut app, "8 MiB");
    key(&mut app, KeyCode::Enter);
    press(&mut app, 'r');
    field(&mut app, "4 MiB");
    key(&mut app, KeyCode::Enter);

    press(&mut app, 'd');
    key(&mut app, KeyCode::Esc);
    assert_eq!(
        app.workspace
            .current()
            .unwrap()
            .plan
            .disk()
            .partitions
            .len(),
        1
    );
    press(&mut app, 'd');
    press(&mut app, 'y');
    assert!(
        app.workspace
            .current()
            .unwrap()
            .plan
            .disk()
            .partitions
            .is_empty()
    );
    press(&mut app, 'u');

    assert!(app.workspace.current().unwrap().plan.can_redo());
    press(&mut app, 'U');
    assert!(
        app.workspace
            .current()
            .unwrap()
            .plan
            .disk()
            .partitions
            .is_empty()
    );
    press(&mut app, 'u');

    press(&mut app, 'e');
    field(&mut app, json.to_str().unwrap());
    key(&mut app, KeyCode::Enter);
    let path = json.with_extension("json");
    let exported: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(exported["projected"]["partitions"][0]["name"], "Data");
    assert_eq!(
        exported["projected"]["partitions"][0]["size_bytes"],
        4 * MIB
    );
    press(&mut app, 'e');
    field(&mut app, json.to_str().unwrap());
    key(&mut app, KeyCode::Enter);
    assert!(matches!(app.dialog, Some(Dialog::Form(ref form)) if form.error.is_some()));
    key(&mut app, KeyCode::Esc);

    press(&mut app, 'w');
    field(&mut app, image.to_str().unwrap());
    key(&mut app, KeyCode::Enter);
    assert!(!image.with_extension("img").exists());
    assert!(render(&mut app, 96, 28).contains("Available"));
    app.handle(Event::Key(KeyEvent::new(
        KeyCode::Char('y'),
        KeyModifiers::CONTROL,
    )));
    assert!(app.workspace.job.is_none());
    press(&mut app, 'y');
    press(&mut app, 'q');
    assert!(!app.exit);
    let result = app
        .workspace
        .job
        .take()
        .unwrap()
        .receiver
        .recv_timeout(Duration::from_secs(30))
        .unwrap();
    let JobResult::Image(Ok(path)) = result else {
        panic!("image job failed")
    };
    assert_eq!(path, image.with_extension("img"));
    let mut file = std::fs::File::open(path).unwrap();
    assert_eq!(file.metadata().unwrap().len(), 32 * MIB);
    file.seek(SeekFrom::Start(512)).unwrap();
    let mut signature = [0; 8];
    file.read_exact(&mut signature).unwrap();
    assert_eq!(&signature, b"EFI PART");
    press(&mut app, 'q');
    assert!(matches!(app.dialog, Some(Dialog::Quit { pending: 2 })));
    press(&mut app, 'y');
    assert!(app.exit);
}

#[test]
fn opening_a_disk_image_is_read_only_and_preserves_the_draft() {
    let mut app = App::default();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("layout.img");
    crate::create_image(&path, &Plan::new_image(4 * MIB).unwrap()).unwrap();
    let before = std::fs::read(&path).unwrap();
    app.workspace.new_image(16 * MIB).unwrap();
    press(&mut app, 'o');
    field(&mut app, path.to_str().unwrap());
    key(&mut app, KeyCode::Enter);
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.workspace.job.is_some() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
        app.workspace.poll_job();
    }
    let drive = app.workspace.current().unwrap();
    assert!(drive.is_inspected() && !drive.editable());
    assert_eq!(app.workspace.drives.len(), 2);
    for action in ['w', 'c', 'r', 'd'] {
        press(&mut app, action);
        assert!(app.dialog.is_none());
    }
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn fixture_inventory_exposes_notes_and_prevents_edits_until_stale_changes_are_undone() {
    let mut disk = Plan::new_image(64 * MIB).unwrap().disk().clone();
    disk.id = "fixture-disk".into();
    disk.name = "Fixture\x1b[2J disk".into();
    disk.partitions.push(Partition {
        partition_token: None,
        write_blocked: false,
        id: "fixture-efi".into(),
        name: "EFI".into(),
        start_bytes: MIB,
        size_bytes: MIB,
        filesystem: Some("FAT32".into()),
        mount_points: vec!["/efi".into()],
        protected: true,
        protection_reason: Some("EFI system partition".into()),
    });
    let mut app = App::default();
    app.workspace.replace_inventory(Inventory {
        disks: vec![disk.clone()],
        warnings: vec!["fixture warning".into()],
    });
    press(&mut app, 'i');
    assert!(render(&mut app, 70, 18).contains("fixture warning"));
    key(&mut app, KeyCode::Esc);
    press(&mut app, '3');
    let details = render(&mut app, 70, 18);
    assert!(details.contains("fixture-disk"));
    assert!(details.contains("Protected partition"));
    key(&mut app, KeyCode::End);
    assert!(render(&mut app, 70, 18).contains("/efi"));
    press(&mut app, 'r');
    assert!(app.dialog.is_none());
    press(&mut app, 'd');
    assert!(app.dialog.is_none());

    press(&mut app, '2');
    assert!(!render(&mut app, 110, 30).contains('\x1b'));
    key(&mut app, KeyCode::Down);
    press(&mut app, 'c');
    field(&mut app, "Draft");
    key(&mut app, KeyCode::Tab);
    field(&mut app, "8 MiB");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.workspace.current().unwrap().plan.operations().len(), 1);

    disk.size_bytes += MIB;
    app.workspace.replace_inventory(Inventory {
        disks: vec![disk.clone()],
        warnings: vec![],
    });
    assert!(app.workspace.current().unwrap().stale());
    press(&mut app, 'e');
    assert!(app.dialog.is_none());
    press(&mut app, 'r');
    assert!(app.dialog.is_none());
    press(&mut app, 'u');
    assert_eq!(app.workspace.current().unwrap().plan.disk(), &disk);
}

#[test]
fn resize_preserves_navigation_and_settings_at_compact_and_wide_sizes() {
    let mut app = App::default();
    press(&mut app, 's');
    field(&mut app, "labels");
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Enter);
    assert!(!app.labels);
    assert!(render(&mut app, 36, 12).contains("[ ] Show partition labels"));
    key(&mut app, KeyCode::Esc);

    press(&mut app, 's');
    field(&mut app, "capacity");
    key(&mut app, KeyCode::Tab);
    key(&mut app, KeyCode::Enter);
    field(&mut app, "128");
    key(&mut app, KeyCode::Enter);
    assert!(render(&mut app, 110, 30).contains("128 MiB"));
    key(&mut app, KeyCode::Esc);
    press(&mut app, 'n');
    key(&mut app, KeyCode::Enter);
    assert_eq!(
        app.workspace.current().unwrap().plan.disk().size_bytes,
        128 * MIB
    );
    assert!(render(&mut app, 36, 12).contains("Partition layout"));
    assert!(render(&mut app, 110, 30).contains("Region details"));
    assert!(render(&mut app, 25, 8).contains("Resize to"));
    press(&mut app, '?');
    assert!(render(&mut app, 80, 18).contains("Keyboard help"));
    key(&mut app, KeyCode::End);
    key(&mut app, KeyCode::Esc);
    press(&mut app, '4');
    assert!(render(&mut app, 36, 12).contains("Queued changes (0)"));
}
