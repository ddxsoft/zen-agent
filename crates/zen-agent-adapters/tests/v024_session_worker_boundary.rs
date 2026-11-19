// Compile the private binary module under the test harness without exporting production helpers.
#[allow(dead_code)]
#[path = "../src/bin/session_worker.rs"]
mod session_worker;
