use std::fs;
use std::process::Command;

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_diskwiz"))
}

#[test]
fn help_and_version_do_not_need_a_gui() {
    let output = cli().arg("--help").output().unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("create-image"));
    let output = cli().arg("--version").output().unwrap();
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        concat!("diskwiz ", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn dwz_supports_both_interfaces_and_handles_redirection() {
    let dwz = || Command::new(env!("CARGO_BIN_EXE_dwz"));
    let version = dwz().arg("--version").output().unwrap();
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8_lossy(&version.stdout).trim(),
        concat!("dwz ", env!("CARGO_PKG_VERSION"))
    );

    let help = dwz().output().unwrap();
    assert!(help.status.success());
    let text = String::from_utf8_lossy(&help.stdout);
    for command in ["Usage: dwz", "tui", "desktop", "create-image"] {
        assert!(text.contains(command), "missing {command} in {text}");
    }
    let output = dwz().arg("tui").output().unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("interactive input and output"));
}

#[test]
fn plan_and_image_commands_replay_operations() {
    let fixture = tempfile::tempdir().unwrap();
    fs::write(
        fixture.path().join("ops.json"),
        r#"[{"kind":"create","start_bytes":1048576,"size_bytes":8388608,"name":"Data"}]"#,
    )
    .unwrap();

    let output = cli()
        .current_dir(fixture.path())
        .args([
            "plan",
            "--image-size",
            "33554432",
            "--operations",
            "ops.json",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["projected"]["partitions"][0]["name"], "Data");
    let terminal_cli = Command::new(env!("CARGO_BIN_EXE_dwz"))
        .current_dir(fixture.path())
        .args([
            "plan",
            "--image-size",
            "33554432",
            "--operations",
            "ops.json",
        ])
        .output()
        .unwrap();
    assert!(terminal_cli.status.success());
    assert_eq!(terminal_cli.stdout, output.stdout);

    let args = [
        "create-image",
        "--image-size",
        "33554432",
        "--operations",
        "ops.json",
        "--output",
        "disk.img",
    ];
    let result = cli()
        .current_dir(fixture.path())
        .args(args)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        fs::metadata(fixture.path().join("disk.img")).unwrap().len(),
        33554432
    );
    let before = fs::read(fixture.path().join("disk.img")).unwrap();
    let inspected = cli()
        .current_dir(fixture.path())
        .args(["inspect", "disk.img", "--json"])
        .output()
        .unwrap();
    assert!(
        inspected.status.success(),
        "{}",
        String::from_utf8_lossy(&inspected.stderr)
    );
    let disk: diskwiz::Disk = serde_json::from_slice(&inspected.stdout).unwrap();
    assert!(disk.read_only && disk.partitions[0].protected);
    assert_eq!(disk.partitions[0].name, "Data");
    assert_eq!(disk.partitions[0].start_bytes, 1048576);
    assert_eq!(fs::read(fixture.path().join("disk.img")).unwrap(), before);
    let output = cli()
        .current_dir(fixture.path())
        .args(args)
        .output()
        .unwrap();
    assert!(!output.status.success());

    fs::write(
        fixture.path().join("ops.json"),
        r#"[{"kind":"delete","partition_id":"missing"}]"#,
    )
    .unwrap();
    let output = cli()
        .current_dir(fixture.path())
        .args([
            "create-image",
            "--image-size",
            "33554432",
            "--operations",
            "ops.json",
            "--output",
            "invalid.img",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!fixture.path().join("invalid.img").exists());
}
