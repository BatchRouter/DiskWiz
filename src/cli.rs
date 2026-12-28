use crate::{Operation, Plan, create_image, inventory, write_plan};
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use std::error::Error;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use wiz_base::json_text::escape_controls;
use wiz_base::terminal::escape;

use crate::terminal;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Open the interactive terminal editor
    Tui,
    /// Open the desktop application
    Desktop,
    /// Read a regular IMG or VHDX file without mounting it
    Inspect {
        #[arg(value_name = "FILE")]
        path: PathBuf,
        /// Emit the disk and its partitions as JSON
        #[arg(long)]
        json: bool,
    },
    /// List disks and their partitions using read-only operating system inventory
    List {
        /// Emit the inventory as JSON
        #[arg(long)]
        json: bool,
    },
    /// Replay operations in memory and export the resulting geometry
    Plan {
        /// Disk ID from list
        #[arg(
            long,
            required_unless_present = "image_size",
            conflicts_with = "image_size"
        )]
        disk: Option<String>,
        /// Size of a new GPT disk image, in bytes
        #[arg(long, value_name = "BYTES")]
        image_size: Option<u64>,
        /// A JSON array of create, delete, or resize operations
        #[arg(long, value_name = "FILE")]
        operations: PathBuf,
        /// Write the plan to a new .json file
        #[arg(long, value_name = "FILE")]
        output: Option<PathBuf>,
    },
    /// Write a new raw GPT .img file from a plan for an empty image
    CreateImage {
        /// Size of the new GPT disk image, in bytes
        #[arg(long, value_name = "BYTES")]
        image_size: u64,
        /// A JSON array of create, delete, or resize operations
        #[arg(long, value_name = "FILE")]
        operations: PathBuf,
        /// A .img file that does not already exist
        #[arg(long, value_name = "FILE")]
        output: PathBuf,
    },
}

#[doc(hidden)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Launcher {
    Desktop,
    Terminal,
}

impl Launcher {
    fn name(self) -> &'static str {
        match self {
            Self::Desktop => "diskwiz",
            Self::Terminal => "dwz",
        }
    }

    fn command(self) -> clap::Command {
        Cli::command().name(self.name()).bin_name(self.name())
    }
}

#[doc(hidden)]
pub fn run_cli(launcher: Launcher) -> ExitCode {
    let args = launcher.command().get_matches();
    let cli = Cli::from_arg_matches(&args).unwrap_or_else(|error| error.exit());
    match run(cli, launcher) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) if broken_pipe(error.as_ref()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}: {}", launcher.name(), terminal_text(&error.to_string()));
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli, launcher: Launcher) -> Result<(), Box<dyn Error>> {
    let interactive = io::stdin().is_terminal() && io::stdout().is_terminal();
    match cli.command {
        None if launcher == Launcher::Terminal && interactive => terminal::run()?,
        None if launcher == Launcher::Terminal || !cfg!(feature = "desktop") => {
            launcher.command().print_help()?;
            writeln!(io::stdout().lock())?;
        }
        None | Some(Command::Desktop) => {
            #[cfg(feature = "desktop")]
            crate::desktop::run()?;
            #[cfg(not(feature = "desktop"))]
            return Err(
                "This build excludes the desktop application. Use dwz tui in a terminal.".into(),
            );
        }
        Some(Command::Tui) if interactive => terminal::run()?,
        Some(Command::Tui) => {
            return Err("The terminal editor needs interactive input and output.".into());
        }
        Some(Command::List { json }) => print_inventory(json, &mut io::stdout().lock())?,
        Some(Command::Inspect { path, json }) => {
            let disk = crate::inspect_image(&path)?;
            let mut out = io::stdout().lock();
            if json {
                writeln!(
                    out,
                    "{}",
                    escape_controls(serde_json::to_string_pretty(&disk)?)
                )?;
            } else {
                print_disk(disk, &mut out)?;
            }
        }
        Some(Command::Plan {
            disk,
            image_size,
            operations,
            output,
        }) => {
            let plan = load_plan(disk.as_deref(), image_size, &operations)?;
            if let Some(output) = output {
                write_plan(&output, &plan)?;
            } else {
                let json = escape_controls(plan.export_json()?);
                writeln!(io::stdout().lock(), "{json}")?;
            }
        }
        Some(Command::CreateImage {
            image_size,
            operations,
            output,
        }) => {
            let plan = load_plan(None, Some(image_size), &operations)?;
            create_image(&output, &plan)?;
            writeln!(
                io::stdout().lock(),
                "Created and verified {}",
                terminal_text(&output.to_string_lossy())
            )?;
        }
    }
    Ok(())
}

fn load_plan(
    disk: Option<&str>,
    image_size: Option<u64>,
    path: &Path,
) -> Result<Plan, Box<dyn Error>> {
    if !fs::metadata(path)?.is_file() {
        return Err("Operations must be supplied in a regular JSON file".into());
    }
    let operations: Vec<Operation> = serde_json::from_slice(&fs::read(path)?)?;
    let mut plan = match image_size {
        Some(size) => Plan::new_image(size)?,
        None => {
            let id = disk.ok_or("Specify a disk ID or an image size")?;
            let report = inventory()?;
            let disk = report
                .disks
                .into_iter()
                .find(|disk| disk.id == id)
                .ok_or_else(|| format!("Disk {id} was not found. Use dwz list to see disk IDs"))?;
            Plan::new(disk)?
        }
    };
    for (index, operation) in operations.into_iter().enumerate() {
        plan.stage(operation)
            .map_err(|error| format!("Operation {}: {error}", index + 1))?;
    }
    Ok(plan)
}

fn print_inventory(json: bool, output: &mut impl Write) -> Result<(), Box<dyn Error>> {
    let report = inventory()?;
    if json {
        let json = escape_controls(serde_json::to_string_pretty(&report)?);
        writeln!(output, "{json}")?;
        return Ok(());
    }

    if report.disks.is_empty() {
        writeln!(output, "No physical disks were reported.")?;
    }
    for disk in report.disks {
        print_disk(disk, output)?;
    }
    for warning in report.warnings {
        writeln!(output, "Warning: {}", terminal_text(&warning))?;
    }
    Ok(())
}

fn print_disk(disk: crate::Disk, output: &mut impl Write) -> io::Result<()> {
    let state = if disk.read_only {
        " · planning disabled"
    } else {
        ""
    };
    writeln!(
        output,
        "{}  {}  {} bytes  {}-byte sectors  {}{}",
        terminal_text(&disk.id),
        terminal_text(&disk.name),
        disk.size_bytes,
        disk.logical_sector_size,
        disk.table,
        state
    )?;
    for (label, value) in [
        ("Model", disk.model),
        ("Media", disk.media_type),
        ("Bus", disk.bus),
    ] {
        if let Some(value) = value {
            writeln!(output, "  {label}  {}", terminal_text(&value))?;
        }
    }
    for (index, partition) in disk.partitions.into_iter().enumerate() {
        let label = if partition.name.trim().is_empty() {
            format!("Partition {}", index + 1)
        } else {
            terminal_text(&partition.name)
        };
        let protected = if partition.protected {
            " · protected"
        } else {
            ""
        };
        write!(
            output,
            "  {}  {}  offset {} bytes  size {} bytes{}",
            terminal_text(&partition.id),
            label,
            partition.start_bytes,
            partition.size_bytes,
            protected
        )?;
        if let Some(fs) = partition.filesystem {
            write!(output, "  {}", terminal_text(&fs))?;
        }
        if !partition.mount_points.is_empty() {
            write!(
                output,
                "  {}",
                terminal_text(&partition.mount_points.join(", "))
            )?;
        }
        if let Some(reason) = partition.protection_reason {
            write!(output, "  {}", terminal_text(&reason))?;
        }
        writeln!(output)?;
    }
    Ok(())
}

pub(crate) fn terminal_text(value: &str) -> String {
    escape(value, &[]).into_owned()
}

fn broken_pipe(error: &(dyn Error + 'static)) -> bool {
    error
        .downcast_ref::<io::Error>()
        .is_some_and(|error| error.kind() == io::ErrorKind::BrokenPipe)
        || error
            .downcast_ref::<serde_json::Error>()
            .is_some_and(|error| error.io_error_kind() == Some(io::ErrorKind::BrokenPipe))
}
