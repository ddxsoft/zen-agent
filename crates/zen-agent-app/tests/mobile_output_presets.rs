#[path = "support/mobile_outputs.rs"]
mod support;
use support::*;
use zen_agent_app::mobile_access::output_presets::load_output_presets;
#[test]
fn trusted_preset_loads_bound_template_and_schemas() {
    let f = contracts().unwrap();
    let root = f.directory.path();
    let r =
        load_output_presets(&root.join("output-presets.json"), root, f.bindings.as_ref()).unwrap();
    assert_eq!(
        r.public_presets(),
        serde_json::json!([{"id":"plain-output","revision":"1"}])
    );
}
#[test]
fn preset_rejects_bad_paths_hashes_and_unknown_bindings() {
    for fault in ["path", "hash", "validator", "source", "unknown_field"] {
        let mut f = contracts().unwrap();
        let root = f.directory.path();
        let p = &mut f.config["presets"][0];
        match fault {
            "path" => p["template"]["path"] = "../outside.md".into(),
            "hash" => p["template"]["sha256"] = "0".repeat(64).into(),
            "validator" => p["validator_binding"] = "arbitrary-validator".into(),
            "source" => p["source_roles"][0]["bindings"][0] = "untrusted-source".into(),
            _ => p["workflow_steps"] = serde_json::json!(["generate", "skip-check"]),
        }
        std::fs::write(root.join("output-presets.json"), f.config.to_string()).unwrap();
        assert!(
            load_output_presets(&root.join("output-presets.json"), root, f.bindings.as_ref())
                .is_err(),
            "{fault}"
        );
    }
}

#[cfg(unix)]
#[test]
fn preset_rejects_symlink_even_when_bytes_match() {
    let mut f = contracts().unwrap();
    let root = f.directory.path();
    std::os::unix::fs::symlink(root.join("prompt.md"), root.join("linked.md")).unwrap();
    f.config["presets"][0]["template"]["path"] = "linked.md".into();
    std::fs::write(root.join("output-presets.json"), f.config.to_string()).unwrap();
    assert!(
        load_output_presets(&root.join("output-presets.json"), root, f.bindings.as_ref()).is_err()
    );
}
