use std::fs::{self, File, Metadata};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use tempfile::NamedTempFile;

pub(super) const LIMIT: u64 = 1024 * 1024;
const FILE: &str = "drafts-v1.json";

pub(super) struct Store {
    // Keep an exclusive lock on a separate, stable file across atomic renames.
    lock: File,
    directory: PathBuf,
    expected: Option<Vec<u8>>,
}

impl Store {
    pub(super) fn local() -> io::Result<Self> {
        #[cfg(windows)]
        let root = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        #[cfg(target_os = "macos")]
        let root = std::env::home_dir().map(|home| home.join("Library/Application Support"));
        #[cfg(not(any(windows, target_os = "macos")))]
        let root = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| std::env::home_dir().map(|home| home.join(".local/state")));

        let root = root.ok_or_else(|| io::Error::other("Local storage unavailable."))?;
        Self::open(root.join("DiskWiz"))
    }

    pub(super) fn open(directory: PathBuf) -> io::Result<Self> {
        check_directory(&directory, true)?;
        let path = directory.join("drafts.lock");
        let mut options = File::options();
        options
            .read(true)
            .write(true)
            .create_new(regular(&path)?.is_none());
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_FLAG_OPEN_REPARSE_POINT.
            // Allow lock contention, but no replacement while the lock is held.
            options.share_mode(3).custom_flags(0x0020_0000);
        }
        let lock = options.open(path)?;
        let meta = lock.metadata()?;
        if !meta.is_file() || linked(&meta) || meta.len() != 0 {
            return Err(io::Error::other("Unexpected recovery lock file."));
        }
        lock.try_lock().map_err(|error| match error {
            fs::TryLockError::WouldBlock => {
                io::Error::other("Another DiskWiz window owns autosave.")
            }
            fs::TryLockError::Error(error) => error,
        })?;
        let expected = read(&directory.join(FILE))?;
        Ok(Self {
            lock,
            directory,
            expected,
        })
    }

    pub(super) fn contents(&self) -> Option<&[u8]> {
        self.expected.as_deref()
    }

    fn check_current(&self, path: &Path) -> io::Result<()> {
        check_directory(&self.directory, false)?;
        let lock = regular(&self.directory.join("drafts.lock"))?
            .ok_or_else(|| io::Error::other("Recovery lock missing."))?;
        if !same_file(&self.lock.metadata()?, &lock) || read(path)? != self.expected {
            return Err(io::Error::other("Recovery file changed outside DiskWiz."));
        }
        Ok(())
    }

    pub(super) fn replace(&mut self, bytes: Option<Vec<u8>>) -> io::Result<()> {
        let path = self.directory.join(FILE);
        self.check_current(&path)?;
        if bytes == self.expected {
            return Ok(());
        }
        if let Some(data) = &bytes {
            let mut temp = NamedTempFile::new_in(&self.directory)?;
            temp.write_all(data)?;
            temp.as_file().sync_all()?;
            if self.expected.is_none() {
                temp.persist_noclobber(path)?;
            } else {
                self.check_current(&path)?;
                temp.persist(path)?;
            }
        } else {
            fs::remove_file(path)?;
        }
        self.expected = bytes;
        Ok(())
    }
}

fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let Some(meta) = regular(path)? else {
        return Ok(None);
    };
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1).custom_flags(0x0020_0000);
    }
    let file = options.open(path)?;
    if !same_file(&file.metadata()?, &meta) {
        return Err(io::Error::other("Recovery file changed while opening."));
    }
    let mut bytes = vec![];
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(io::Error::other("Recovery file exceeds 1 MiB."));
    }
    Ok(Some(bytes))
}

fn same_file(opened: &Metadata, expected: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if opened.dev() != expected.dev() || opened.ino() != expected.ino() {
            return false;
        }
    }
    opened.is_file() && !linked(opened) && opened.len() == expected.len()
}

fn regular(path: &Path) -> io::Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && !linked(&meta) => Ok(Some(meta)),
        Ok(_) => Err(io::Error::other("Expected a regular recovery file.")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn linked(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

fn check_directory(directory: &Path, create: bool) -> io::Result<()> {
    if !directory.is_absolute() || directory.components().any(|c| c == Component::ParentDir) {
        return Err(io::Error::other(
            "Expected an absolute local recovery directory.",
        ));
    }
    #[cfg(windows)]
    crate::image::validate_windows_path(directory, true).map_err(io::Error::other)?;
    // Check each component before traversing it, including junctions on Windows.
    for path in directory.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let metadata = match fs::symlink_metadata(path) {
            Err(error) if create && error.kind() == io::ErrorKind::NotFound => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::DirBuilderExt;
                    fs::DirBuilder::new().mode(0o700).create(path)?;
                }
                #[cfg(not(unix))]
                fs::create_dir(path)?;
                fs::symlink_metadata(path)?
            }
            metadata => metadata?,
        };
        if !metadata.is_dir() || linked(&metadata) {
            return Err(io::Error::other(
                "Recovery directory must not contain links.",
            ));
        }
    }
    Ok(())
}
