//! Read-only disk inventory, in-memory partition planning, and creation of new GPT image files.

#![forbid(unsafe_code)]

mod cli;
#[cfg(feature = "desktop")]
mod desktop;
mod image;
mod inspect;
mod inventory;
mod plan;
mod terminal;
mod workspace;

#[doc(hidden)]
pub use cli::{Launcher, run_cli};

use std::fmt;
use std::io;

pub use image::{create_image, write_plan};
pub use inspect::inspect_image;
pub use inventory::{Disk, Inventory, Partition, PartitionTable, inventory};
pub use plan::{Extent, Operation, Plan};

#[derive(Debug)]
pub struct DiskWizError(String);

impl DiskWizError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for DiskWizError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.0)
    }
}

impl std::error::Error for DiskWizError {}

impl From<io::Error> for DiskWizError {
    fn from(error: io::Error) -> Self {
        Self::new(error.to_string())
    }
}

impl From<serde_json::Error> for DiskWizError {
    fn from(error: serde_json::Error) -> Self {
        Self::new(error.to_string())
    }
}
