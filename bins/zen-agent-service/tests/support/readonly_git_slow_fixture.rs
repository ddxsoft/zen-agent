// Live-test-only executable. Never linked into or dispatched by the shipped
// Git worker. Registered by the test host as a separate hash-bound descriptor.
fn main() {
    use std::io::Read;
    let args: Vec<_> = std::env::args().collect();
    assert_eq!(args.get(1).map(String::as_str), Some("--protocol"));
    assert_eq!(
        args.get(2).map(String::as_str),
        Some("v0.22.0-readonly-git-query-v1")
    );
    let mut input = Vec::new();
    std::io::stdin()
        .take(65_537)
        .read_to_end(&mut input)
        .unwrap();
    assert!(!input.is_empty() && input.len() <= 65_536);
    // The real coordinator must terminate this sealed workload on timeout or
    // cancellation; it never emits an output that could count as a Git query.
    std::thread::sleep(std::time::Duration::from_secs(60));
    std::process::exit(70);
}
