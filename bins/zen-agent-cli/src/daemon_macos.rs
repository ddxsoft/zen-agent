//! Identity checks for managed macOS daemons. A PID alone can be reused.
use super::{parse_loopback_socket_addr, PersonalDaemonPidRecord};

#[cfg(target_os = "macos")]
pub(super) fn read_process_start_ticks(pid: u32) -> Option<u64> {
    let native_pid = i32::try_from(pid).ok().filter(|p| *p > 1)?;
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    // SAFETY: the buffer owns exactly one proc_bsdinfo and we require a full result.
    let bytes = unsafe {
        libc::proc_pidinfo(
            native_pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if bytes != size {
        return None;
    }
    // SAFETY: proc_pidinfo filled the entire structure. geteuid has no preconditions.
    let (info, uid) = unsafe { (info.assume_init(), libc::geteuid()) };
    if info.pbi_pid != pid || info.pbi_uid != uid || info.pbi_status == libc::SZOMB {
        return None;
    }
    info.pbi_start_tvsec
        .checked_mul(1_000_000)?
        .checked_add(info.pbi_start_tvusec)
        .filter(|ticks| *ticks != 0)
}

#[cfg(target_os = "macos")]
pub(super) fn matches(record: &PersonalDaemonPidRecord) -> bool {
    let Some(expected) = record.process_start_ticks else {
        return false;
    };
    if read_process_start_ticks(record.pid) != Some(expected) {
        return false;
    }
    // SAFETY: _SC_ARG_MAX is a valid query; reject errors and excessive sizes.
    let limit = unsafe { libc::sysconf(libc::_SC_ARG_MAX) };
    if !(1..=8 * 1024 * 1024).contains(&limit) {
        return false;
    }
    // KERN_PROCARGS2 can include the environment after argv. Never log or retain it.
    let mut buf = zeroize::Zeroizing::new(vec![0_u8; limit as usize]);
    let mut len = buf.len();
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, record.pid as i32];
    // SAFETY: mib and buf are live for the call; len starts at the buffer capacity.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            buf.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    rc == 0
        && len <= buf.len()
        && argv_matches(&buf[..len], record)
        && read_process_start_ticks(record.pid) == Some(expected)
}

fn argv_matches(raw: &[u8], record: &PersonalDaemonPidRecord) -> bool {
    let (Some(name), Some(addr)) = (
        record.binary_name.as_deref().filter(|n| !n.is_empty()),
        parse_loopback_socket_addr(&record.endpoint),
    ) else {
        return false;
    };
    // Darwin returns a native argc, the executable path, NUL padding, then argv.
    let Some((count, data)) = raw.split_first_chunk::<4>() else {
        return false;
    };
    let argc = i32::from_ne_bytes(*count);
    let Some(path_end) = data.iter().position(|b| *b == 0) else {
        return false;
    };
    let Some(start) = data[path_end..].iter().position(|b| *b != 0) else {
        return false;
    };
    let mut args = data[path_end + start..]
        .split_inclusive(|b| *b == 0)
        .map_while(|s| s.strip_suffix(&[0]));
    // A shebang script launched via ZEN_PERSONAL_BIN adds the interpreter as argv[0].
    match argc {
        6 => {}
        7 => {
            args.next();
        }
        _ => return false,
    }
    args.next()
        .and_then(|arg| arg.rsplit(|b| *b == b'/').next())
        == Some(name.as_bytes())
        && args.next() == Some(b"serve" as &[u8])
        && args.next() == Some(b"--bind-address" as &[u8])
        && args.next() == Some(addr.to_string().as_bytes())
        && args.next() == Some(b"--profile-dir" as &[u8])
        && args.next() == Some(record.profile_dir.as_os_str().as_encoded_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> PersonalDaemonPidRecord {
        PersonalDaemonPidRecord {
            pid: 42,
            endpoint: "http://localhost:50051".into(),
            profile_dir: "/tmp/test dir".into(),
            log_path: "zen-personal.log".into(),
            started_at: "2026-11-28T00:00:00Z".into(),
            process_start_ticks: Some(123),
            binary_name: Some("zen-personal".into()),
        }
    }

    fn arguments(argc: i32, binary: &[u8]) -> Vec<u8> {
        let mut raw = argc.to_ne_bytes().to_vec();
        raw.extend_from_slice(b"/path/to/executable\0\0\0");
        raw.extend_from_slice(binary);
        raw.extend_from_slice(b"\0serve\0--bind-address\0");
        raw.extend_from_slice(b"127.0.0.1:50051\0--profile-dir\0/tmp/test dir\0");
        raw
    }

    #[test]
    fn matches_the_exact_daemon_arguments_for_a_binary_or_script() {
        let raw = arguments(6, b"/bin/zen-personal");
        assert!(argv_matches(&raw, &record()));
        let mut script = arguments(7, b"python3\0/tmp/zen-personal");
        script.extend_from_slice(b"OTHER=unrelated\0");
        assert!(argv_matches(&script, &record()));
        assert!(!argv_matches(&arguments(6, b"not-zen-personal"), &record()));
        let mut wrong = record();
        wrong.profile_dir.push("other");
        assert!(!argv_matches(&raw, &wrong));
        wrong = record();
        wrong.endpoint = "abcdef无效".into();
        assert!(!argv_matches(&raw, &wrong));
        wrong.endpoint = "http://127.0.0.1:50052".into();
        assert!(!argv_matches(&raw, &wrong));
    }

    #[test]
    fn rejects_invalid_counts_truncation_and_arguments_in_the_environment() {
        let raw = arguments(6, b"zen-personal");
        for end in 0..raw.len() {
            assert!(!argv_matches(&raw[..end], &record()));
        }
        for count in [-1, 0, 1, 5, 7, i32::MAX] {
            assert!(!argv_matches(&arguments(count, b"zen-personal"), &record()));
        }
    }
}
