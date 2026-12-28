use super::*;
use crate::Inventory;
use crate::workspace::MIB;
use std::fs;
use tempfile::TempDir;

fn open(folder: &TempDir) -> Workspace {
    let mut workspace = Workspace::default();
    workspace.enable_test_recovery(&folder.path().canonicalize().unwrap());
    workspace
}

fn inventory(size: u64) -> Inventory {
    let mut disk = Plan::new_image(size).unwrap().disk().clone();
    disk.id = "physical-fixture".into();
    Inventory {
        disks: vec![disk],
        warnings: vec![],
    }
}

fn create() -> Operation {
    Operation::Create {
        name: "Data".into(),
        start_bytes: MIB,
        size_bytes: MIB,
    }
}

#[test]
fn restored_drafts_only_attach_to_exact_layouts_and_never_schedule_writes() {
    let folder = tempfile::tempdir().unwrap();
    let mut first = open(&folder);
    first.replace_inventory(inventory(8 * MIB));
    first.stage(create()).unwrap();
    first.new_image(16 * MIB).unwrap();
    first.stage(create()).unwrap();
    let expected = first.current().unwrap().plan.disk().clone();
    first.undo();
    first.redo();
    drop(first);

    let mut second = open(&folder);
    assert_eq!(
        second.recovery_offer().unwrap(),
        "1 image draft  ·  1 physical plan"
    );
    second.replace_inventory(inventory(9 * MIB));
    second.restore_drafts().unwrap();
    assert!(second.job.is_none());
    assert!(second.drives[0].plan.operations().is_empty());
    assert_eq!(second.current().unwrap().plan.disk(), &expected);
    assert!(second.autosave_status().unwrap().contains("Unmatched"));
    second.undo();
    drop(second);

    let mut third = open(&folder);
    third.replace_inventory(inventory(8 * MIB));
    third.restore_drafts().unwrap();
    assert_eq!(third.drives[0].plan.operations(), &[create()]);
    assert!(third.drives[1].plan.operations().is_empty());
    assert!(!third.drives[1].plan.can_redo());
    assert!(third.job.is_none());
}

#[test]
fn autosave_excludes_inspections_and_clears_the_last_undone_physical_draft() {
    let folder = tempfile::tempdir().unwrap();
    let mut workspace = open(&folder);
    let file = folder.path().join("drafts-v1.json");
    let disk = inventory(8 * MIB).disks.remove(0);
    let plan = Plan::inspected(disk, None).unwrap();
    workspace
        .drives
        .push(Drive::new("inspection".into(), None, plan));
    workspace.replace_inventory(inventory(8 * MIB));
    workspace.stage(create()).unwrap();
    assert!(file.exists());
    workspace.undo();
    assert!(!file.exists());
    workspace.redo();
    assert!(file.exists());
}

#[test]
fn second_window_and_deferred_offer_leave_drafts_intact_until_explicit_discard() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("drafts-v1.json");
    let mut first = open(&folder);
    first.new_image(8 * MIB).unwrap();
    let saved = fs::read(&file).unwrap();
    let mut other = open(&folder);
    other.new_image(9 * MIB).unwrap();
    assert!(other.autosave_status().unwrap().contains("Autosave off"));
    assert_eq!(fs::read(&file).unwrap(), saved);
    drop(first);
    let mut later = open(&folder);
    later.defer_recovery();
    later.new_image(12 * MIB).unwrap();
    assert!(later.recovery_offer().is_none());
    assert_eq!(fs::read(&file).unwrap(), saved);
    drop(later);
    let mut last = open(&folder);
    last.discard_drafts().unwrap();
    assert!(!file.exists());
    last.new_image(10 * MIB).unwrap();
    assert_ne!(fs::read(&file).unwrap(), saved);
}

#[test]
fn closing_requires_the_reviewed_selection_and_successful_recovery_update() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("drafts-v1.json");
    let mut workspace = open(&folder);
    workspace.replace_inventory(inventory(8 * MIB));
    assert!(workspace.close_image("physical-fixture").is_err());
    workspace.new_image(10 * MIB).unwrap();
    workspace.new_image(12 * MIB).unwrap();
    assert!(workspace.close_image("image:1").is_err());
    workspace.open_image(folder.path().join("missing.img"), || {});
    assert!(workspace.close_image("image:2").is_err());
    workspace.job.take().unwrap().receiver.recv().unwrap();
    workspace.close_image("image:2").unwrap();
    assert_eq!(workspace.current.as_deref(), Some("image:1"));
    let saved = fs::read(&file).unwrap();
    assert_eq!(Snapshot::replay(&saved).unwrap().len(), 1);
    fs::write(&file, b"external data").unwrap();
    assert!(workspace.close_image("image:1").is_err());
    assert_eq!(workspace.current.as_deref(), Some("image:1"));
    assert_eq!(fs::read(&file).unwrap(), b"external data");
    fs::write(&file, saved).unwrap();
    workspace.close_image("image:1").unwrap();
    assert!(!file.exists());
    let inspection = Plan::inspected(inventory(8 * MIB).disks.remove(0), None).unwrap();
    workspace
        .drives
        .push(Drive::new("inspection".into(), None, inspection));
    workspace.current = Some("inspection".into());
    workspace.close_image("inspection").unwrap();
    assert_eq!(workspace.current.as_deref(), Some("physical-fixture"));
}

#[test]
fn redo_cannot_revive_a_physical_plan_above_the_session_limit() {
    let folder = tempfile::tempdir().unwrap();
    let mut workspace = open(&folder);
    workspace.replace_inventory(inventory(8 * MIB));
    workspace.stage(create()).unwrap();
    workspace.undo();
    for _ in 0..MAX_DRAFTS {
        workspace.new_image(8 * MIB).unwrap();
    }
    workspace.current = Some("physical-fixture".into());
    workspace.redo();
    assert!(workspace.notice.as_ref().unwrap().error);
    assert!(workspace.current().unwrap().plan.operations().is_empty());
    assert!(workspace.current().unwrap().plan.can_redo());
    workspace.current = Some("image:1".into());
    workspace.close_image("image:1").unwrap();
    workspace.current = Some("physical-fixture".into());
    workspace.redo();
    assert_eq!(workspace.current().unwrap().plan.operations(), &[create()]);
}

#[test]
fn invalid_replays_oversized_files_and_foreign_contents_are_preserved() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("drafts-v1.json");
    let mut source = open(&folder);
    source.new_image(8 * MIB).unwrap();
    source.stage(create()).unwrap();
    drop(source);
    let mut saved: Snapshot = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    saved.drafts[0].operations.push(create()); // overlapping operation
    for data in [
        serde_json::to_vec(&saved).unwrap(),
        vec![0; 1024 * 1024 + 1],
        b"unrelated file".to_vec(),
    ] {
        fs::write(&file, &data).unwrap();
        let mut workspace = open(&folder);
        assert!(workspace.recovery_offer().is_none());
        assert!(workspace.restore_drafts().is_err());
        assert!(workspace.discard_drafts().is_err());
        workspace.new_image(8 * MIB).unwrap();
        assert_eq!(fs::read(&file).unwrap(), data);
    }
}

#[test]
fn external_changes_and_session_limits_never_overwrite_existing_files() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("drafts-v1.json");
    let mut workspace = open(&folder);
    for _ in 0..MAX_DRAFTS {
        workspace.new_image(8 * MIB).unwrap();
    }
    let saved = fs::read(&file).unwrap();
    assert!(
        workspace
            .new_image(8 * MIB)
            .unwrap_err()
            .contains("Close an image")
    );
    assert_eq!(workspace.drives.len(), MAX_DRAFTS);
    assert_eq!(fs::read(&file).unwrap(), saved);
    workspace.stage(create()).unwrap();
    assert_ne!(fs::read(&file).unwrap(), saved);
    drop(workspace);
    let mut later = open(&folder);
    fs::write(&file, b"external replacement").unwrap();
    assert!(later.discard_drafts().is_err());
    assert_eq!(fs::read(&file).unwrap(), b"external replacement");
}

#[cfg(unix)]
#[test]
fn symlinks_are_rejected_for_the_directory_lock_and_snapshot() {
    use std::os::unix::fs::symlink;
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().canonicalize().unwrap();
    let victim = path.join("victim");
    fs::write(&victim, b"private").unwrap();
    symlink(&path, path.join("directory")).unwrap();
    assert!(Store::open(path.join("directory")).is_err());
    for name in ["drafts.lock", "drafts-v1.json"] {
        symlink(&victim, path.join(name)).unwrap();
        assert!(Store::open(path.clone()).is_err());
        fs::remove_file(path.join(name)).unwrap();
    }
    assert_eq!(fs::read(victim).unwrap(), b"private");
}
