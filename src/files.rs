use std::{
    cmp::Ordering,
    ffi::CString,
    fs::{self, File, Metadata, OpenOptions},
    io::{self, ErrorKind},
    os::unix::{
        ffi::OsStrExt,
        fs::{symlink, MetadataExt},
    },
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Folder,
    Image,
    Document,
    Video,
    Audio,
    Code,
    Archive,
    File,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Folder => "Folder",
            Self::Image => "Image",
            Self::Document => "Document",
            Self::Video => "Video",
            Self::Audio => "Audio",
            Self::Code => "Code",
            Self::Archive => "Archive",
            Self::File => "File",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Folder => "folder-symbolic",
            Self::Image => "image-x-generic-symbolic",
            Self::Document => "text-x-generic-symbolic",
            Self::Video => "video-x-generic-symbolic",
            Self::Audio => "audio-x-generic-symbolic",
            Self::Code => "text-x-script-symbolic",
            Self::Archive => "package-x-generic-symbolic",
            Self::File => "text-x-preview-symbolic",
        }
    }
}

#[derive(Clone)]
pub struct Entry {
    pub mime: Option<String>,
    pub path: PathBuf,
    pub name: String,
    pub kind: Kind,
    pub extension: String,
    pub size: u64,
    pub regular: bool,
    pub modified: Option<SystemTime>,
    pub hidden: bool,
}

pub fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

impl Entry {
    pub fn read(path: PathBuf) -> io::Result<Self> {
        let link = fs::symlink_metadata(&path)?;
        let meta = if link.is_symlink() {
            fs::metadata(&path).unwrap_or(link)
        } else {
            link
        };
        let extension = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        let kind = if meta.is_dir() {
            Kind::Folder
        } else {
            match extension.as_str() {
                "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tiff" | "svg" | "ico"
                | "avif" => Kind::Image,
                "pdf" | "txt" | "md" | "csv" | "tsv" | "rtf" | "odt" | "doc" | "docx" | "xlsx"
                | "ods" | "pptx" | "odp" | "epub" | "log" => Kind::Document,
                "mp4" | "webm" | "mkv" | "mov" | "avi" | "mpeg" | "m4v" => Kind::Video,
                "mp3" | "ogg" | "wav" | "flac" | "m4a" | "opus" | "aac" => Kind::Audio,
                "rs" | "c" | "cpp" | "h" | "js" | "ts" | "tsx" | "jsx" | "py" | "sh" | "json"
                | "toml" | "yaml" | "yml" | "xml" | "html" | "css" | "go" | "sql" => Kind::Code,
                "zip" | "tar" | "gz" | "xz" | "zst" | "7z" | "rar" | "bz2" => Kind::Archive,
                _ => Kind::File,
            }
        };
        let name = name(&path);
        Ok(Self {
            mime: None,
            hidden: name.starts_with('.'),
            name,
            path,
            kind,
            extension,
            size: meta.len(),
            regular: meta.is_file(),
            modified: meta.modified().ok(),
        })
    }
}

pub fn list(path: &Path) -> io::Result<(Vec<Entry>, usize)> {
    let mut entries = Vec::new();
    let mut skipped = 0;
    for child in fs::read_dir(path)? {
        match child.and_then(|child| Entry::read(child.path())) {
            Ok(entry) => entries.push(entry),
            Err(_) => skipped += 1,
        }
    }
    Ok((entries, skipped))
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Name,
    Modified,
    Type,
    Size,
    Extension,
}

impl Sort {
    pub const ALL: [Self; 5] = [
        Self::Name,
        Self::Modified,
        Self::Type,
        Self::Size,
        Self::Extension,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Modified => "Date modified",
            Self::Type => "Type",
            Self::Size => "Size",
            Self::Extension => "Extension",
        }
    }
}

pub fn sort(entries: &mut [Entry], key: Sort, descending: bool, folders_first: bool) {
    entries.sort_by_cached_key(|entry| {
        gtk::glib::FilenameCollationKey::from(&entry.name.to_lowercase())
    });
    entries.sort_by(|a, b| {
        if folders_first {
            let order = (b.kind == Kind::Folder).cmp(&(a.kind == Kind::Folder));
            if order != Ordering::Equal {
                return order;
            }
        }
        let order = match key {
            Sort::Name => Ordering::Equal,
            Sort::Modified => a.modified.cmp(&b.modified),
            Sort::Type => a.kind.name().cmp(b.kind.name()),
            Sort::Size => a.size.cmp(&b.size),
            Sort::Extension => a.extension.cmp(&b.extension),
        };
        if descending && key != Sort::Name {
            order.reverse()
        } else {
            order
        }
    });
    if descending && key == Sort::Name {
        let split = if folders_first {
            entries.partition_point(|entry| entry.kind == Kind::Folder)
        } else {
            0
        };
        entries[..split].reverse();
        entries[split..].reverse();
    }
}

pub fn size(bytes: u64) -> String {
    let mut value = bytes as f64;
    for unit in ["B", "KB", "MB", "GB", "TB"] {
        if value < 1024.0 || unit == "TB" {
            return if unit == "B" {
                format!("{bytes} B")
            } else {
                format!("{value:.1} {unit}")
            };
        }
        value /= 1024.0;
    }
    unreachable!()
}

pub fn date(modified: Option<SystemTime>) -> String {
    modified
        .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
        .and_then(|time| gtk::glib::DateTime::from_unix_local(time.as_secs() as i64).ok())
        .and_then(|time| time.format("%b %e, %Y").ok())
        .map_or_else(|| "—".into(), |date| date.to_string())
}

fn rename_noreplace(source: &Path, target: &Path) -> io::Result<()> {
    let source = CString::new(source.as_os_str().as_bytes())?;
    let target = CString::new(target.as_os_str().as_bytes())?;
    // Both paths live until the call returns. The kernel checks the destination atomically.
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            target.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn rename_unavailable(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::EXDEV | libc::EOPNOTSUPP | libc::EINVAL | libc::ENOSYS)
    )
}

fn remove(path: &Path, meta: &Metadata) -> io::Result<()> {
    if meta.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

fn copy_new(source: &Path, target: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(source)?;
    if meta.is_symlink() {
        return symlink(fs::read_link(source)?, target);
    }
    let result = if meta.is_dir() {
        fs::create_dir(target)?;
        (|| {
            for child in fs::read_dir(source)? {
                let child = child?;
                copy_new(&child.path(), &target.join(child.file_name()))?;
            }
            fs::set_permissions(target, meta.permissions())
        })()
    } else if meta.is_file() {
        let mut input = File::open(source)?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(target)?;
        (|| {
            io::copy(&mut input, &mut output)?;
            output.set_permissions(meta.permissions())?;
            if let Ok(modified) = meta.modified() {
                output.set_modified(modified)?;
            }
            output.sync_all()
        })()
    } else {
        return Err(io::Error::new(
            ErrorKind::Unsupported,
            "Special files cannot be copied",
        ));
    };
    if let Err(error) = result {
        if let Err(cleanup) = remove(target, &meta) {
            return Err(io::Error::other(format!(
                "{error}. Cleanup failed at {}: {cleanup}",
                target.display()
            )));
        }
        return Err(error);
    }
    Ok(())
}

#[derive(PartialEq, Eq)]
struct Stamp {
    path: PathBuf,
    directory: bool,
    device: u64,
    inode: u64,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl Stamp {
    fn read(path: PathBuf) -> io::Result<Self> {
        let meta = fs::symlink_metadata(&path)?;
        Ok(Self {
            path,
            directory: meta.is_dir(),
            device: meta.dev(),
            inode: meta.ino(),
            size: meta.len(),
            modified: (meta.mtime(), meta.mtime_nsec()),
            changed: (meta.ctime(), meta.ctime_nsec()),
        })
    }
}

fn snapshot(path: &Path, stamps: &mut Vec<Stamp>) -> io::Result<()> {
    let stamp = Stamp::read(path.to_path_buf())?;
    if stamp.directory {
        for child in fs::read_dir(path)? {
            snapshot(&child?.path(), stamps)?;
        }
    }
    // Record children first so removals can use remove_dir and preserve new files.
    stamps.push(stamp);
    Ok(())
}

fn remove_copied(stamps: Vec<Stamp>) -> io::Result<()> {
    let changed = || io::Error::other("The source changed during the copy");
    for stamp in &stamps {
        if Stamp::read(stamp.path.clone())? != *stamp {
            return Err(changed());
        }
    }
    for stamp in stamps {
        let current = Stamp::read(stamp.path.clone())?;
        if stamp.directory {
            if !current.directory || current.inode != stamp.inode || current.device != stamp.device
            {
                return Err(changed());
            }
            fs::remove_dir(&stamp.path)?;
        } else {
            // Removing a different hard link can update ctime for this same inode.
            if current.directory
                || current.inode != stamp.inode
                || current.device != stamp.device
                || current.modified != stamp.modified
                || current.size != stamp.size
            {
                return Err(changed());
            }
            fs::remove_file(&stamp.path)?;
        }
    }
    Ok(())
}

pub fn transfer(source: &Path, folder: &Path, moving: bool) -> io::Result<PathBuf> {
    let leaf = source.file_name().ok_or_else(|| {
        io::Error::new(ErrorKind::InvalidInput, "Cannot transfer a filesystem root")
    })?;
    let meta = fs::symlink_metadata(source)?;
    let folder = folder.canonicalize()?;
    if !folder.is_dir() {
        return Err(io::Error::new(
            ErrorKind::NotADirectory,
            "Destination must be a folder",
        ));
    }
    if meta.is_dir() && folder.starts_with(source.canonicalize()?) {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "Cannot transfer a folder into itself",
        ));
    }
    let target = folder.join(leaf);
    if moving {
        match rename_noreplace(source, &target) {
            Ok(()) => return Ok(target),
            Err(error) if rename_unavailable(&error) => {}
            Err(error) => return Err(error),
        }
    }
    match fs::symlink_metadata(&target) {
        Ok(_) => {
            return Err(io::Error::new(
                ErrorKind::AlreadyExists,
                "An item with this name already exists",
            ))
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut copied_sources = Vec::new();
    if moving {
        snapshot(source, &mut copied_sources)?;
    }
    let stage = tempfile::Builder::new()
        .prefix(".filum-transfer-")
        .tempdir_in(&folder)?;
    let staged = stage.path().join(leaf);
    copy_new(source, &staged)?;
    match rename_noreplace(&staged, &target) {
        Ok(()) => {}
        Err(error) if rename_unavailable(&error) => copy_new(&staged, &target)?,
        Err(error) => return Err(error),
    }
    if moving {
        remove_copied(copied_sources).map_err(|error| {
            io::Error::other(format!(
                "Copied to {}, but could not remove the source completely: {error}",
                target.display()
            ))
        })?;
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_nested_copies_and_preserves_symlinks() -> io::Result<()> {
        let workspace = tempfile::tempdir()?;
        let left = workspace.path().join("left");
        let right = workspace.path().join("right");
        fs::create_dir_all(left.join("project/sub"))?;
        fs::create_dir(&right)?;
        fs::write(left.join("project/sub/file"), "contents")?;
        symlink("sub/file", left.join("project/link"))?;
        let copied = transfer(&left.join("project"), &right, false)?;
        assert_eq!(fs::read(copied.join("sub/file"))?, b"contents");
        assert_eq!(fs::read_link(copied.join("link"))?, Path::new("sub/file"));
        assert!(left.join("project").is_dir());
        Ok(())
    }

    #[test]
    fn never_overwrites_and_rejects_descendant_moves() -> io::Result<()> {
        let workspace = tempfile::tempdir()?;
        let left = workspace.path().join("left");
        let right = workspace.path().join("right");
        fs::create_dir_all(left.join("nested"))?;
        fs::create_dir(&right)?;
        fs::write(left.join("same"), "source")?;
        fs::write(right.join("same"), "target")?;
        assert_eq!(
            transfer(&left.join("same"), &right, true)
                .unwrap_err()
                .kind(),
            ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(right.join("same"))?, b"target");
        assert_eq!(fs::read(left.join("same"))?, b"source");
        assert!(transfer(&left, &left.join("nested"), true).is_err());
        fs::write(left.join("new"), "move me")?;
        assert_eq!(
            transfer(&left.join("new"), &right, true)?,
            right.join("new")
        );
        assert!(!left.join("new").exists());
        Ok(())
    }
}
