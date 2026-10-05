use std::io::Read;
use std::path::Path;

#[derive(Debug)]
pub(crate) enum SkillIoError {
    Io(std::io::Error),
    TooLarge,
    NonRegular,
    Changed,
    InvalidLimit,
}

impl std::fmt::Display for SkillIoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "skill file read failed: {error}"),
            Self::TooLarge => f.write_str("skill.io.file_too_large"),
            Self::NonRegular => f.write_str("skill.io.non_regular_file"),
            Self::Changed => f.write_str("skill file changed while reading"),
            Self::InvalidLimit => f.write_str("invalid skill file read limit"),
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

pub(crate) fn inspect_skill_file(
    path: &Path,
    limit: u64,
) -> Result<std::fs::Metadata, SkillIoError> {
    let before = std::fs::symlink_metadata(path).map_err(SkillIoError::Io)?;
    if !before.is_file() || before.file_type().is_symlink() {
        return Err(SkillIoError::NonRegular);
    }
    if before.len() > limit {
        return Err(SkillIoError::TooLarge);
    }
    Ok(before)
}

pub(crate) fn read_skill_file(path: &Path, limit: u64) -> Result<Vec<u8>, SkillIoError> {
    let before = inspect_skill_file(path, limit)?;
    let file = std::fs::File::open(path).map_err(SkillIoError::Io)?;
    let opened = file.metadata().map_err(SkillIoError::Io)?;
    if !opened.is_file() {
        return Err(SkillIoError::NonRegular);
    }
    if opened.len() != before.len() || opened.modified().ok() != before.modified().ok() {
        return Err(SkillIoError::Changed);
    }
    let bytes = read_capped_bytes(&file, limit)?;
    let after = file.metadata().map_err(SkillIoError::Io)?;
    let path_after = std::fs::symlink_metadata(path).map_err(SkillIoError::Io)?;
    if !path_after.is_file()
        || path_after.file_type().is_symlink()
        || after.len() != opened.len()
        || path_after.len() != opened.len()
        || after.modified().ok() != opened.modified().ok()
        || path_after.modified().ok() != opened.modified().ok()
    {
        return Err(SkillIoError::Changed);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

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
