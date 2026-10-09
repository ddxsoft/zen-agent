use super::{
    path_policy::{is_sensitive_path, validate_path_syntax},
    FileAccessError,
};
use sha2::{Digest, Sha256};
use std::ffi::{OsStr, OsString};
use std::fs::{File, Metadata, OpenOptions, ReadDir};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};

type Result<T> = std::result::Result<T, FileAccessError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileObservation {
    identity: (u64, u64),
    pub size: u64,
    modified: Option<std::time::SystemTime>,
}
impl FileObservation {
    pub(crate) fn version_token(&self) -> String {
        format!(
            "sha256:{:x}",
            Sha256::digest(format!("{:?}", self).as_bytes())
        )
    }
    fn capture(file: &File) -> Result<Self> {
        let metadata = file.metadata()?;
        Ok(Self {
            identity: file_identity(file)?,
            size: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }
}

pub(crate) struct PinnedWorkspace {
    root: PathBuf,
    handle: File,
}
pub(crate) struct PinnedParent {
    held: Vec<(File, PathBuf)>,
    missing: Vec<OsString>,
    leaf: OsString,
    target: PathBuf,
}
pub(crate) struct OpenedRegular {
    file: File,
    parent: PinnedParent,
    before: FileObservation,
}

impl PinnedWorkspace {
    pub(crate) fn open(root: &Path) -> Result<Self> {
        if is_link_or_reparse(&std::fs::symlink_metadata(root)?) {
            return Err(FileAccessError::LinkOrReparse);
        }
        let root = plain_absolute(&root.canonicalize()?);
        let handle = open_directory(&root)?;
        Ok(Self { root, handle })
    }
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }
    pub(crate) fn verify_root(&self) -> Result<()> {
        if file_identity(&self.handle)? != file_identity(&open_directory(&self.root)?)? {
            return Err(FileAccessError::ResourceChanged);
        }
        Ok(())
    }
    pub(crate) fn resolve(&self, cwd: &Path, input: &Path) -> Result<PathBuf> {
        validate_path_syntax(input)?;
        let cwd = plain_absolute(cwd);
        let cwd_relative = cwd
            .strip_prefix(&self.root)
            .map_err(|_| FileAccessError::OutsideRoot)?;
        // Validate and open the lexical working directory; canonicalizing it would follow aliases.
        let _cwd_guard = self.open_directory_relative(cwd_relative)?;
        let joined = if input.is_absolute() {
            plain_absolute(input)
        } else {
            cwd.join(input)
        };
        let relative = joined
            .strip_prefix(&self.root)
            .map_err(|_| FileAccessError::OutsideRoot)?;
        if is_sensitive_path(relative) {
            return Err(FileAccessError::SensitivePath);
        }
        let mut normalized = PathBuf::new();
        for component in relative.components() {
            match component {
                Component::Normal(name) => normalized.push(name),
                Component::CurDir => {}
                Component::ParentDir => {
                    if !normalized.pop() {
                        return Err(FileAccessError::OutsideRoot);
                    }
                }
                _ => return Err(FileAccessError::OutsideRoot),
            }
        }
        if is_sensitive_path(&normalized) {
            return Err(FileAccessError::SensitivePath);
        }
        Ok(self.root.join(normalized))
    }
    pub(crate) fn pin_parent(
        &self,
        cwd: &Path,
        input: &Path,
        allow_missing: bool,
    ) -> Result<PinnedParent> {
        let target = self.resolve(cwd, input)?;
        let relative = target
            .strip_prefix(&self.root)
            .map_err(|_| FileAccessError::OutsideRoot)?;
        let leaf = relative
            .file_name()
            .ok_or(FileAccessError::NonRegular)?
            .to_os_string();
        let mut held = vec![(self.handle.try_clone()?, self.root.clone())];
        let mut missing = Vec::new();
        for component in relative.parent().unwrap_or(Path::new("")).components() {
            let Component::Normal(name) = component else {
                return Err(FileAccessError::OutsideRoot);
            };
            if !missing.is_empty() {
                missing.push(name.to_os_string());
                continue;
            }
            let (parent, path) = held.last().ok_or(FileAccessError::ResourceChanged)?;
            let path = path.join(name);
            match open_child_directory(parent, &path, name) {
                Ok(file) => held.push((file, path)),
                Err(FileAccessError::Io(error))
                    if allow_missing && error.kind() == std::io::ErrorKind::NotFound =>
                {
                    missing.push(name.to_os_string())
                }
                Err(error) => return Err(error),
            }
        }
        Ok(PinnedParent {
            held,
            missing,
            leaf,
            target,
        })
    }
    pub(crate) fn open_regular(&self, cwd: &Path, input: &Path) -> Result<OpenedRegular> {
        self.pin_parent(cwd, input, false)?.open_existing(false)
    }
    pub(crate) fn open_directory_relative(&self, relative: &Path) -> Result<Vec<(File, PathBuf)>> {
        validate_path_syntax(relative)?;
        if is_sensitive_path(relative) {
            return Err(FileAccessError::SensitivePath);
        }
        let mut held = vec![(self.handle.try_clone()?, self.root.clone())];
        for component in relative.components() {
            if component == Component::CurDir {
                continue;
            }
            let Component::Normal(name) = component else {
                return Err(FileAccessError::OutsideRoot);
            };
            let (parent, path) = held.last().ok_or(FileAccessError::ResourceChanged)?;
            let path = path.join(name);
            let file = open_child_directory(parent, &path, name)?;
            held.push((file, path));
        }
        Ok(held)
    }
}

impl PinnedParent {
    pub(crate) fn target(&self) -> &Path {
        &self.target
    }
    pub(crate) fn verify_location(&self) -> Result<()> {
        for (held, path) in &self.held {
            let current = open_directory(path)?;
            if file_identity(held)? != file_identity(&current)? {
                return Err(FileAccessError::ResourceChanged);
            }
        }
        Ok(())
    }
    pub(crate) fn open_existing(self, writable: bool) -> Result<OpenedRegular> {
        if !self.missing.is_empty() {
            return Err(std::io::Error::from(std::io::ErrorKind::NotFound).into());
        }
        self.verify_location()?;
        let (parent, _) = self.held.last().ok_or(FileAccessError::ResourceChanged)?;
        let file = open_child_regular(parent, &self.target, &self.leaf, writable, false)?;
        let before = FileObservation::capture(&file)?;
        let opened = OpenedRegular {
            file,
            parent: self,
            before,
        };
        opened.verify_unchanged()?;
        Ok(opened)
    }
    pub(crate) fn create_regular(mut self, create_dirs: bool) -> Result<OpenedRegular> {
        if !self.missing.is_empty() && !create_dirs {
            return Err(std::io::Error::from(std::io::ErrorKind::NotFound).into());
        }
        self.verify_location()?;
        for name in std::mem::take(&mut self.missing) {
            let (parent, path) = self.held.last().ok_or(FileAccessError::ResourceChanged)?;
            let path = path.join(&name);
            create_child_directory(parent, &path, &name)?;
            let child = open_child_directory(parent, &path, &name)?;
            self.held.push((child, path));
        }
        let (parent, _) = self.held.last().ok_or(FileAccessError::ResourceChanged)?;
        let file = open_child_regular(parent, &self.target, &self.leaf, true, true)?;
        let before = FileObservation::capture(&file)?;
        Ok(OpenedRegular {
            file,
            parent: self,
            before,
        })
    }
}
impl OpenedRegular {
    pub(crate) fn file_mut(&mut self) -> &mut File {
        &mut self.file
    }
    pub(crate) fn observation(&self) -> &FileObservation {
        &self.before
    }
    pub(crate) fn verify_unchanged(&self) -> Result<()> {
        self.parent.verify_location()?;
        if self.before != FileObservation::capture(&self.file)? {
            return Err(FileAccessError::ResourceChanged);
        }
        let (parent, _) = self
            .parent
            .held
            .last()
            .ok_or(FileAccessError::ResourceChanged)?;
        let current = open_child_file(parent, &self.parent.target, &self.parent.leaf)?;
        if self.before != FileObservation::capture(&current)? {
            return Err(FileAccessError::ResourceChanged);
        }
        Ok(())
    }
    pub(crate) fn replace_content(&mut self, content: &[u8]) -> Result<()> {
        self.verify_unchanged()?;
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(content)?;
        self.file.set_len(content.len() as u64)?;
        self.file.sync_data()?;
        self.before = FileObservation::capture(&self.file)?;
        self.verify_unchanged()
    }
}

fn plain_absolute(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        if let Some(rest) = text.strip_prefix("\\\\?\\UNC\\") {
            return PathBuf::from(format!("\\\\{rest}"));
        }
        if let Some(rest) = text.strip_prefix("\\\\?\\") {
            return PathBuf::from(rest);
        }
    }
    path.to_path_buf()
}
pub(crate) fn is_link_or_reparse(metadata: &Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}
pub(crate) fn file_identity(file: &File) -> Result<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = file.metadata()?;
        Ok((metadata.dev(), metadata.ino()))
    }
    #[cfg(windows)]
    {
        let info = windows_information(file)?;
        Ok((
            info.dwVolumeSerialNumber as u64,
            ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
        ))
    }
}
fn validate_regular(file: &File) -> Result<()> {
    let metadata = file.metadata()?;
    if is_link_or_reparse(&metadata) {
        return Err(FileAccessError::LinkOrReparse);
    }
    if !metadata.is_file() {
        return Err(FileAccessError::NonRegular);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.nlink() != 1 {
            return Err(FileAccessError::LinkOrReparse);
        }
    }
    #[cfg(windows)]
    {
        if windows_information(file)?.nNumberOfLinks != 1 {
            return Err(FileAccessError::LinkOrReparse);
        }
    }
    Ok(())
}
#[cfg(windows)]
fn windows_information(
    file: &File,
) -> Result<windows_sys::Win32::Storage::FileSystem::BY_HANDLE_FILE_INFORMATION> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(info)
}
pub(crate) fn open_directory(path: &Path) -> Result<File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        Ok(OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)?)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        let metadata = file.metadata()?;
        if is_link_or_reparse(&metadata) {
            return Err(FileAccessError::LinkOrReparse);
        }
        if !metadata.is_dir() {
            return Err(FileAccessError::NonRegular);
        }
        Ok(file)
    }
}
pub(crate) fn open_child_directory(parent: &File, path: &Path, name: &OsStr) -> Result<File> {
    #[cfg(unix)]
    {
        let _ = path;
        open_child_unix(
            parent,
            name,
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    }
    #[cfg(windows)]
    {
        let _ = (parent, name);
        open_directory(path)
    }
}
pub(crate) fn open_child_file(parent: &File, path: &Path, name: &OsStr) -> Result<File> {
    open_child_regular(parent, path, name, false, false)
}
fn open_child_regular(
    parent: &File,
    path: &Path,
    name: &OsStr,
    writable: bool,
    create: bool,
) -> Result<File> {
    #[cfg(unix)]
    let file = {
        let _ = path;
        let flags = (if writable {
            libc::O_RDWR
        } else {
            libc::O_RDONLY
        }) | libc::O_NOFOLLOW
            | libc::O_NONBLOCK
            | libc::O_CLOEXEC
            | (if create {
                libc::O_CREAT | libc::O_EXCL
            } else {
                0
            });
        open_child_unix(parent, name, flags)?
    };
    #[cfg(windows)]
    let file = {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
        };
        let _ = (parent, name);
        OpenOptions::new()
            .read(true)
            .write(writable)
            .create_new(create)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?
    };
    validate_regular(&file)?;
    Ok(file)
}
#[cfg(unix)]
fn open_child_unix(parent: &File, name: &OsStr, flags: i32) -> Result<File> {
    use std::os::unix::{
        ffi::OsStrExt,
        io::{AsRawFd, FromRawFd},
    };
    let name = std::ffi::CString::new(name.as_bytes()).map_err(|_| FileAccessError::OutsideRoot)?;
    let fd = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags, 0o600) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}
fn create_child_directory(parent: &File, path: &Path, name: &OsStr) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::{ffi::OsStrExt, io::AsRawFd};
        let _ = path;
        let name =
            std::ffi::CString::new(name.as_bytes()).map_err(|_| FileAccessError::OutsideRoot)?;
        if unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) } == 0 {
            return Ok(());
        }
        let error = std::io::Error::last_os_error();
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            Ok(())
        } else {
            Err(error.into())
        }
    }
    #[cfg(windows)]
    {
        let _ = (parent, name);
        match std::fs::create_dir(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}
pub(crate) fn read_directory(directory: &File, path: &Path) -> Result<ReadDir> {
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let _ = path;
        #[cfg(target_os = "linux")]
        let path = format!("/proc/self/fd/{}", directory.as_raw_fd());
        #[cfg(not(target_os = "linux"))]
        let path = format!("/dev/fd/{}", directory.as_raw_fd());
        Ok(std::fs::read_dir(path)?)
    }
    #[cfg(windows)]
    {
        let _ = directory;
        Ok(std::fs::read_dir(path)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn handles_keep_siblings_inside_authorized_root_and_reject_hardlinks() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        std::fs::create_dir(root.path().join("sub"))?;
        std::fs::write(root.path().join("note.txt"), "normal")?;
        std::fs::write(root.path().join(".env"), "synthetic")?;
        std::fs::hard_link(root.path().join(".env"), root.path().join("alias.txt"))?;
        let workspace = PinnedWorkspace::open(root.path())?;
        let normal = workspace.open_regular(&root.path().join("sub"), Path::new("../note.txt"))?;
        assert_eq!(normal.observation().size, 6);
        normal.verify_unchanged()?;
        assert!(workspace
            .open_regular(root.path(), Path::new("../outside"))
            .is_err());
        drop(normal);
        assert!(workspace
            .open_regular(root.path(), Path::new("alias.txt"))
            .is_err());
        Ok(())
    }
    #[test]
    fn handles_preview_missing_parent_is_side_effect_free() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let workspace = PinnedWorkspace::open(root.path())?;
        let parent = workspace.pin_parent(root.path(), Path::new("a/b/note.txt"), true)?;
        assert!(!root.path().join("a").exists());
        let mut file = parent.create_regular(true)?;
        file.replace_content(b"new")?;
        file.verify_unchanged()?;
        assert_eq!(file.observation().size, 3);
        Ok(())
    }
    #[test]
    fn handles_parent_replacement_is_blocked_or_detected() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        std::fs::create_dir(root.path().join("sub"))?;
        std::fs::write(root.path().join("sub/note.txt"), "normal")?;
        let workspace = PinnedWorkspace::open(root.path())?;
        let file = workspace.open_regular(root.path(), Path::new("sub/note.txt"))?;
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let signal = barrier.clone();
        let before = root.path().join("sub");
        let after = root.path().join("moved");
        let attacker = std::thread::spawn(move || {
            signal.wait();
            std::fs::rename(before, after)
        });
        barrier.wait();
        let replaced = attacker.join().unwrap().is_ok();
        if replaced {
            assert!(file.verify_unchanged().is_err());
        } else {
            file.verify_unchanged()?;
        }
        Ok(())
    }
}
