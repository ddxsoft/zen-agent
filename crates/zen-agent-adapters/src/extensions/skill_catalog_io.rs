use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SkillBudgetExceeded {
    pub request: bool,
    pub resource: &'static str,
}

impl std::fmt::Display for SkillBudgetExceeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "skill.io.{}_budget_exceeded:{}",
            if self.request { "catalog" } else { "package" },
            self.resource
        )
    }
}
impl std::error::Error for SkillBudgetExceeded {}

#[derive(Default)]
struct PackageUsage {
    entries: u64,
    read_bytes: u64,
}

pub(crate) struct SkillScanBudget {
    entries: u64,
    read_bytes: u64,
    candidates: u64,
    max_entries: u64,
    max_depth: usize,
    max_read_bytes: u64,
    packages: BTreeMap<PathBuf, PackageUsage>,
}

impl Default for SkillScanBudget {
    fn default() -> Self {
        Self {
            entries: 0,
            read_bytes: 0,
            candidates: 0,
            max_entries: 16_384,
            max_depth: 32,
            max_read_bytes: 64 * 1024 * 1024,
            packages: BTreeMap::new(),
        }
    }
}

impl SkillScanBudget {
    pub(crate) fn visit_entry(&mut self, depth: usize) -> Result<(), SkillBudgetExceeded> {
        if depth > self.max_depth {
            return Err(SkillBudgetExceeded {
                request: true,
                resource: "depth",
            });
        }
        checked_charge(&mut self.entries, 1, self.max_entries).map_err(|_| SkillBudgetExceeded {
            request: true,
            resource: "entries",
        })
    }
    pub(crate) fn start_package(&mut self, root: &Path) -> Result<(), SkillBudgetExceeded> {
        checked_charge(&mut self.candidates, 1, 1024).map_err(|_| SkillBudgetExceeded {
            request: true,
            resource: "packages",
        })?;
        self.packages.entry(root.to_owned()).or_default();
        Ok(())
    }
    pub(crate) fn visit_package_entry(
        &mut self,
        root: &Path,
        depth: usize,
    ) -> Result<(), SkillBudgetExceeded> {
        self.visit_entry(depth + 1)?;
        self.check_package_entry(root, depth)
    }
    pub(crate) fn check_package_entry(
        &mut self,
        root: &Path,
        depth: usize,
    ) -> Result<(), SkillBudgetExceeded> {
        if depth > 16 {
            return Err(SkillBudgetExceeded {
                request: false,
                resource: "depth",
            });
        }
        checked_charge(
            &mut self.packages.entry(root.to_owned()).or_default().entries,
            1,
            256,
        )
        .map_err(|_| SkillBudgetExceeded {
            request: false,
            resource: "entries",
        })
    }
    pub(crate) fn charge_read(&mut self, bytes: usize) -> Result<(), SkillBudgetExceeded> {
        checked_charge(&mut self.read_bytes, bytes as u64, self.max_read_bytes).map_err(|_| {
            SkillBudgetExceeded {
                request: true,
                resource: "read_bytes",
            }
        })
    }
    fn remaining(&self, root: &Path) -> Result<u64, SkillBudgetExceeded> {
        let request = self.max_read_bytes.saturating_sub(self.read_bytes);
        if request == 0 {
            return Err(SkillBudgetExceeded {
                request: true,
                resource: "read_bytes",
            });
        }
        let package = (4 * 1024 * 1024u64)
            .saturating_sub(self.packages.get(root).map(|v| v.read_bytes).unwrap_or(0));
        if package == 0 {
            return Err(SkillBudgetExceeded {
                request: false,
                resource: "read_bytes",
            });
        }
        Ok(request.min(package))
    }
    fn charge_package_read(
        &mut self,
        root: &Path,
        bytes: usize,
    ) -> Result<(), SkillBudgetExceeded> {
        self.charge_read(bytes)?;
        checked_charge(
            &mut self.packages.entry(root.to_owned()).or_default().read_bytes,
            bytes as u64,
            4 * 1024 * 1024,
        )
        .map_err(|_| SkillBudgetExceeded {
            request: false,
            resource: "read_bytes",
        })
    }
    #[cfg(test)]
    pub(crate) fn for_test(max_entries: u64, max_depth: usize, max_read_bytes: u64) -> Self {
        Self {
            max_entries,
            max_depth,
            max_read_bytes,
            ..Self::default()
        }
    }
}

pub(crate) fn checked_charge(used: &mut u64, amount: u64, limit: u64) -> Result<(), ()> {
    let next = used.checked_add(amount).ok_or(())?;
    if next > limit {
        return Err(());
    }
    *used = next;
    Ok(())
}

#[derive(Debug)]
pub(crate) enum SkillIoError {
    Io(std::io::Error),
    TooLarge,
    NonRegular,
    Changed,
    InvalidLimit,
    Budget(SkillBudgetExceeded),
}

impl std::fmt::Display for SkillIoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "skill file read failed: {error}"),
            Self::TooLarge => f.write_str("skill.io.file_too_large"),
            Self::NonRegular => f.write_str("skill.io.non_regular_file"),
            Self::Changed => f.write_str("skill file changed while reading"),
            Self::InvalidLimit => f.write_str("invalid skill file read limit"),
            Self::Budget(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for SkillIoError {}

pub(crate) fn read_capped_bytes<R: Read>(reader: R, limit: u64) -> Result<Vec<u8>, SkillIoError> {
    let detection_limit = limit.checked_add(1).ok_or(SkillIoError::InvalidLimit)?;
    let mut bytes = Vec::new();
    reader
        .take(detection_limit)
        .read_to_end(&mut bytes)
        .map_err(SkillIoError::Io)?;
    if bytes.len() as u64 > limit {
        return Err(SkillIoError::TooLarge);
    }
    Ok(bytes)
}

pub(crate) fn is_symlink_or_reparse_point(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

pub(crate) fn inspect_skill_file(
    path: &Path,
    limit: u64,
) -> Result<std::fs::Metadata, SkillIoError> {
    let before = std::fs::symlink_metadata(path).map_err(SkillIoError::Io)?;
    if !before.is_file() || is_symlink_or_reparse_point(&before) {
        return Err(SkillIoError::NonRegular);
    }
    if before.len() > limit {
        return Err(SkillIoError::TooLarge);
    }
    Ok(before)
}

#[cfg(test)]
pub(crate) fn read_skill_file(path: &Path, limit: u64) -> Result<Vec<u8>, SkillIoError> {
    read_file_with(path, limit, |_| {})
}

pub(crate) fn read_verified_skill_file(path: &Path, limit: u64) -> Result<Vec<u8>, SkillIoError> {
    read_file_with(path, limit, |_| {})
}

pub(crate) fn read_budgeted_skill_file(
    path: &Path,
    root: &Path,
    limit: u64,
    budget: &mut SkillScanBudget,
) -> Result<Vec<u8>, SkillIoError> {
    let metadata = inspect_skill_file(path, limit)?;
    let remaining = budget.remaining(root).map_err(SkillIoError::Budget)?;
    // Reserve the growth-detection byte before opening the file.
    if metadata.len().saturating_add(1) > remaining {
        let request_remaining = budget.max_read_bytes.saturating_sub(budget.read_bytes);
        let request = metadata.len().saturating_add(1) > request_remaining;
        return Err(SkillIoError::Budget(SkillBudgetExceeded {
            request,
            resource: "read_bytes",
        }));
    }
    let capped_limit = limit.min(remaining - 1);
    let mut charge_error = None;
    let result = read_file_with(path, capped_limit, |count| {
        if let Err(error) = budget.charge_package_read(root, count) {
            charge_error = Some(error);
        }
    });
    if let Some(error) = charge_error {
        return Err(SkillIoError::Budget(error));
    }
    match result {
        Err(SkillIoError::TooLarge) if capped_limit < limit => {
            Err(SkillIoError::Budget(SkillBudgetExceeded {
                request: budget.max_read_bytes.saturating_sub(budget.read_bytes) == 0,
                resource: "read_bytes",
            }))
        }
        other => other,
    }
}

pub(crate) fn open_regular_nofollow(path: &Path) -> Result<std::fs::File, SkillIoError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .map_err(|error| {
                if error.raw_os_error() == Some(libc::ELOOP) {
                    SkillIoError::NonRegular
                } else {
                    SkillIoError::Io(error)
                }
            })
    }
    #[cfg(not(unix))]
    {
        std::fs::File::open(path).map_err(SkillIoError::Io)
    }
}

fn read_file_with(
    path: &Path,
    limit: u64,
    mut charge: impl FnMut(usize),
) -> Result<Vec<u8>, SkillIoError> {
    let before = inspect_skill_file(path, limit)?;
    let file = open_regular_nofollow(path)?;
    let opened = file.metadata().map_err(SkillIoError::Io)?;
    if !opened.is_file() {
        return Err(SkillIoError::NonRegular);
    }
    if opened.len() != before.len() || opened.modified().ok() != before.modified().ok() {
        return Err(SkillIoError::Changed);
    }
    let bytes = read_capped_with_charge(&file, limit, &mut charge)?;
    let after = file.metadata().map_err(SkillIoError::Io)?;
    let path_after = std::fs::symlink_metadata(path).map_err(SkillIoError::Io)?;
    if !path_after.is_file()
        || is_symlink_or_reparse_point(&path_after)
        || after.len() != opened.len()
        || path_after.len() != opened.len()
        || after.modified().ok() != opened.modified().ok()
        || path_after.modified().ok() != opened.modified().ok()
    {
        return Err(SkillIoError::Changed);
    }
    Ok(bytes)
}

fn read_capped_with_charge<R: Read>(
    reader: R,
    limit: u64,
    charge: impl FnMut(usize),
) -> Result<Vec<u8>, SkillIoError> {
    struct ChargedReader<R, F> {
        reader: R,
        charge: F,
    }
    impl<R: Read, F: FnMut(usize)> Read for ChargedReader<R, F> {
        fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
            let count = self.reader.read(bytes)?;
            (self.charge)(count);
            Ok(count)
        }
    }
    read_capped_bytes(ChargedReader { reader, charge }, limit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn scan_budget_counts_real_reads_and_rejects_before_next_visit() {
        let mut budget = SkillScanBudget::for_test(2, 1, 8);
        assert!(budget.visit_entry(1).is_ok());
        assert!(budget.visit_entry(1).is_ok());
        assert!(budget.visit_entry(1).is_err());
        assert!(budget.visit_entry(2).is_err());
        assert!(budget.charge_read(8).is_ok());
        assert!(budget.charge_read(1).is_err());
        assert_eq!(budget.entries, 2);
        assert_eq!(budget.read_bytes, 8);
    }

    #[test]
    fn scan_budget_counts_reads_and_rejects_before_open() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("file");
        std::fs::write(&path, b"12345678").unwrap();
        let mut budget = SkillScanBudget::for_test(8, 8, 8);
        assert!(matches!(
            read_budgeted_skill_file(&path, temp.path(), 16, &mut budget),
            Err(SkillIoError::Budget(_))
        ));
        assert_eq!(budget.read_bytes, 0);
        let mut budget = SkillScanBudget::for_test(8, 8, 10);
        assert_eq!(
            read_budgeted_skill_file(&path, temp.path(), 16, &mut budget)
                .unwrap()
                .len(),
            8
        );
        assert_eq!(budget.read_bytes, 8);
        assert!(matches!(
            read_budgeted_skill_file(&path, temp.path(), 16, &mut budget),
            Err(SkillIoError::Budget(_))
        ));
        assert_eq!(budget.read_bytes, 8);
    }

    struct Counted<'a> {
        count: &'a Cell<usize>,
        remaining: usize,
    }
    impl Read for Counted<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            let count = buffer.len().min(self.remaining);
            buffer[..count].fill(b'x');
            self.remaining -= count;
            self.count.set(self.count.get() + count);
            Ok(count)
        }
    }

    #[test]
    fn scan_budget_charges_reads_even_when_growth_is_rejected() {
        let count = Cell::new(0);
        let mut budget = SkillScanBudget::for_test(10, 32, 10);
        let result = read_capped_with_charge(
            Counted {
                count: &count,
                remaining: 100,
            },
            8,
            |bytes| {
                budget
                    .charge_package_read(Path::new("package"), bytes)
                    .unwrap()
            },
        );
        assert!(matches!(result, Err(SkillIoError::TooLarge)));
        assert_eq!(count.get(), 9);
        assert_eq!(budget.read_bytes, 9);
        assert_eq!(budget.packages[Path::new("package")].read_bytes, 9);
    }

    #[test]
    fn growing_reader_stops_at_detection_byte() {
        let count = Cell::new(0);
        let result = read_capped_bytes(
            Counted {
                count: &count,
                remaining: 1_000_000,
            },
            65_536,
        );
        assert!(matches!(result, Err(SkillIoError::TooLarge)));
        assert_eq!(count.get(), 65_537);
    }

    #[test]
    fn exact_boundary_and_overflow_limit() {
        assert_eq!(
            read_capped_bytes(&vec![b'x'; 65_536][..], 65_536)
                .unwrap()
                .len(),
            65_536
        );
        assert!(matches!(
            read_capped_bytes(&[][..], u64::MAX),
            Err(SkillIoError::InvalidLimit)
        ));
    }

    #[test]
    fn known_oversize_and_non_regular_are_rejected_before_open() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("large");
        std::fs::write(&path, [0; 9]).unwrap();
        assert!(matches!(
            read_skill_file(&path, 8),
            Err(SkillIoError::TooLarge)
        ));
        assert!(matches!(
            read_skill_file(temp.path(), 8),
            Err(SkillIoError::NonRegular)
        ));
    }
}
