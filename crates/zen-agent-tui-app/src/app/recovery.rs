pub const MAX_RECONNECT_ATTEMPTS: u32 = 5;

pub const fn next_reconnect_attempt(current: u32) -> Option<u32> {
    let Some(next) = current.checked_add(1) else {
        return None;
    };
    if next <= MAX_RECONNECT_ATTEMPTS {
        Some(next)
    } else {
        None
    }
}
