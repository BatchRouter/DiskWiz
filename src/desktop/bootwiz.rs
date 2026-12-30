//! Opens BootWiz, which writes images to sticks. DiskWiz itself changes no
//! physical disk.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use eframe::egui::{Context, OpenUrl};

const PAGE: &str = "https://github.com/BatchRouter/BootWiz#install";

/// Launching a program from PATH or a user installation must not give
/// that program an elevated access token. Fail closed if the probe fails.
#[cfg(all(windows, not(test)))]
fn user_launch_allowed() -> bool {
    use std::os::windows::process::CommandExt;
    let Some(system) = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|root| root.is_absolute())
        .map(|root| root.join("System32"))
    else {
        return false;
    };
    if !system.is_dir() {
        return false;
    }
    let script = concat!(
        "$ErrorActionPreference='Stop';",
        "$user=[Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent());",
        "[Console]::Write($user.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator))"
    );
    Command::new(system.join("WindowsPowerShell/v1.0/powershell.exe"))
        .current_dir(system)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-NoLogo",
            "-Command",
            script,
        ])
        .stdin(Stdio::null())
        .creation_flags(0x0800_0000)
        .output()
        .is_ok_and(|out| out.status.success() && out.stderr.is_empty() && out.stdout == b"False")
}

pub(super) fn available() -> bool {
    #[cfg(all(windows, not(test)))]
    {
        static USER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *USER.get_or_init(user_launch_allowed)
    }
    #[cfg(any(not(windows), test))]
    {
        true
    }
}

/// Opens BootWiz, or the page to get it when it is not installed.
pub fn open(ctx: &Context) {
    if !available() {
        return;
    }
    let ctx = ctx.clone();
    // Asking ExeWiz can take a moment.
    std::thread::spawn(move || {
        let started =
            find("BootWiz", "bootwiz").is_some_and(|program| start(Command::new(program)));
        if !started && !open_package() {
            ctx.open_url(OpenUrl::new_tab(PAGE));
            ctx.request_repaint();
        }
    });
}

fn start(mut command: Command) -> bool {
    let command = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let Ok(mut child) = command.spawn() else {
        return false;
    };
    std::thread::spawn(move || child.wait());
    true
}

/// Starts the copy that ExeWiz or StoreWiz installed.
fn open_package() -> bool {
    let Some(ewiz) = find("ExeWiz", "ewiz") else {
        return false;
    };
    let mut list = Command::new(&ewiz);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut list, 0x0800_0000); // no console window
    let Ok(answer) = list.arg("list").stdin(Stdio::null()).output() else {
        return false;
    };
    let Some(package) = installed(&answer.stdout) else {
        return false;
    };
    let mut run = Command::new(ewiz);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut run, 0x0800_0000);
    run.arg("run").arg(package);
    start(run)
}

/// Where ExeWiz has BootWiz, from what `ewiz list` says.
fn installed(list: &[u8]) -> Option<PathBuf> {
    let list: Vec<serde_json::Value> = serde_json::from_slice(list).ok()?;
    let entry = list.iter().find(|entry| {
        entry["installed"] == true
            && entry["info"]["id"]
                .as_str()
                .is_some_and(|id| id.eq_ignore_ascii_case("com.batchrouter.bootwiz"))
    })?;
    entry["path"].as_str().map(PathBuf::from)
}

fn find(app: &str, name: &str) -> Option<PathBuf> {
    let env = |key| std::env::var_os(key).map(PathBuf::from);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut places: Vec<PathBuf> = std::env::split_paths(&path)
        .filter(|folder| folder.is_absolute())
        .collect();
    if cfg!(windows) {
        places.extend(env("LOCALAPPDATA").map(|data| data.join("Programs").join(app)));
    } else {
        let home = env("HOME");
        places.extend(home.iter().map(|home| home.join(".local/bin")));
        places.extend(["/usr/local/bin", "/usr/bin"].map(PathBuf::from));
        if cfg!(target_os = "macos") {
            let bundle = format!("Applications/{app}.app/Contents/MacOS");
            places.push(Path::new("/").join(&bundle));
            places.extend(home.map(|home| home.join(bundle)));
        }
    }
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    places
        .into_iter()
        .map(|folder| folder.join(&file))
        .find(|file| file.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_installed_bootwiz_is_used() {
        let list = |id: &str, installed: bool| {
            format!(
                r#"[{{"info":{{"id":"com.a"}},"path":"/a","installed":true}},{{"info":{{"id":"{id}"}},"path":"/b.ewz","installed":{installed}}}]"#
            )
        };
        let found = |id, there| installed(list(id, there).as_bytes());
        assert_eq!(
            found("com.batchrouter.bootwiz", true),
            Some("/b.ewz".into())
        );
        assert_eq!(found("com.batchrouter.bootwiz", false), None);
        assert_eq!(found("com.other", true), None);
        assert_eq!(installed(b"an error"), None);
        assert_eq!(find("BootWiz", "no program has this name"), None);
    }
}
