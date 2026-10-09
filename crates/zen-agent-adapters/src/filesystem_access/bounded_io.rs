use std::io::Read;

#[derive(Debug)]
pub(crate) enum BoundedReadError {
    Io(std::io::Error),
    TooLarge,
    InvalidLimit,
}
impl std::fmt::Display for BoundedReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Io(_) => "fs.io_error",
            Self::TooLarge => "file exceeds byte limit",
            Self::InvalidLimit => "fs.invalid_limit",
        })
    }
}
impl std::error::Error for BoundedReadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}
pub(crate) fn read_capped_bytes<R: Read>(
    reader: R,
    limit: u64,
) -> Result<Vec<u8>, BoundedReadError> {
    let detection = limit.checked_add(1).ok_or(BoundedReadError::InvalidLimit)?;
    let mut bytes = Vec::new();
    reader
        .take(detection)
        .read_to_end(&mut bytes)
        .map_err(BoundedReadError::Io)?;
    if bytes.len() as u64 > limit {
        return Err(BoundedReadError::TooLarge);
    }
    Ok(bytes)
}
pub(crate) fn utf8_prefix(bytes: &[u8], at_eof: bool) -> Result<&str, std::str::Utf8Error> {
    match std::str::from_utf8(bytes) {
        Ok(text) => Ok(text),
        Err(error) if !at_eof && error.error_len().is_none() => {
            std::str::from_utf8(&bytes[..error.valid_up_to()])
        }
        Err(error) => Err(error),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    struct Counted<'a> {
        inner: std::io::Cursor<Vec<u8>>,
        bytes: &'a Cell<usize>,
    }
    impl Read for Counted<'_> {
        fn read(&mut self, output: &mut [u8]) -> std::io::Result<usize> {
            let read = self.inner.read(output)?;
            self.bytes.set(self.bytes.get() + read);
            Ok(read)
        }
    }
    #[test]
    fn bounded_io_never_reads_beyond_limit_plus_detection_byte() {
        let count = Cell::new(0);
        assert!(matches!(
            read_capped_bytes(
                Counted {
                    inner: std::io::Cursor::new(vec![1; 100_000]),
                    bytes: &count
                },
                8
            ),
            Err(BoundedReadError::TooLarge)
        ));
        assert_eq!(count.get(), 9);
        assert_eq!(read_capped_bytes(&b"12345678"[..], 8).unwrap(), b"12345678");
        assert!(matches!(
            read_capped_bytes(&b""[..], u64::MAX),
            Err(BoundedReadError::InvalidLimit)
        ));
    }
    #[test]
    fn bounded_io_utf8_distinguishes_partial_character_from_invalid_file() {
        for text in ["é", "中", "😀"] {
            for cut in 1..text.len() {
                assert_eq!(utf8_prefix(&text.as_bytes()[..cut], false).unwrap(), "");
                assert!(utf8_prefix(&text.as_bytes()[..cut], true).is_err());
            }
            assert_eq!(utf8_prefix(text.as_bytes(), true).unwrap(), text);
        }
        assert!(utf8_prefix(&[0xff], false).is_err());
    }
}
