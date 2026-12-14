use crate::DiskWizError;
use serde::{Deserialize, Serialize};
use std::fmt;

#[cfg(any(target_os = "linux", test))]
mod linux;
#[cfg(any(target_os = "macos", test))]
mod macos;
#[cfg(any(target_os = "windows", test))]
mod windows;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartitionTable {
    Gpt,
    Mbr,
    #[default]
    Unknown,
}

impl fmt::Display for PartitionTable {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::Gpt => "GPT",
            Self::Mbr => "MBR",
            Self::Unknown => "Unknown",
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Partition {
    pub id: String,
    pub name: String,
    pub start_bytes: u64,
    pub size_bytes: u64,
    pub filesystem: Option<String>,
    pub mount_points: Vec<String>,
    pub protected: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Disk {
    pub id: String,
    pub name: String,
    pub size_bytes: u64,
    pub logical_sector_size: u32,
    pub table: PartitionTable,
    pub read_only: bool,
    pub partitions: Vec<Partition>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inventory {
    pub disks: Vec<Disk>,
    pub warnings: Vec<String>,
}

pub fn inventory() -> Result<Inventory, DiskWizError> {
    #[cfg(target_os = "windows")]
    return windows::read();
    #[cfg(target_os = "linux")]
    return linux::read();
    #[cfg(target_os = "macos")]
    return macos::read();
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    Err(DiskWizError::new(
        "Disk inventory is unavailable on this operating system",
    ))
}

fn run(command: &mut std::process::Command, name: &str) -> Result<Vec<u8>, DiskWizError> {
    use std::process::Stdio;

    let output = command
        .stdin(Stdio::null())
        .output()
        .map_err(|error| DiskWizError::new(format!("Couldn't run {name}: {error}")))?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    Err(DiskWizError::new(format!(
        "{name} exited with {}: {}",
        output.status,
        diagnostic.trim()
    )))
}

fn ordered(inventory: &mut Inventory) {
    for disk in &mut inventory.disks {
        disk.partitions
            .sort_unstable_by_key(|partition| partition.start_bytes);
    }
}
