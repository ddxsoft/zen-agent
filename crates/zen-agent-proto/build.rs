fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-env-changed=PROTOC");
    if std::env::var_os("PROTOC").is_none() {
        std::env::set_var("PROTOC", protoc_bin_vendored::protoc_bin_path()?);
    }

    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR")?);
    let descriptor_path = out_dir.join("zen_agent_control_plane.bin");

    tonic_build::configure()
        .type_attribute(".zenagent.control.v1.PendingTurnInteraction", "#[derive(Eq)]")
        .file_descriptor_set_path(descriptor_path)
        .compile_protos(
            &[
                "proto/zen_agent/control_plane.proto",
                "proto/zen_agent/skill_control.proto",
            ],
            &["proto"],
        )?;

    println!("cargo:rerun-if-changed=proto/zen_agent/control_plane.proto");
    println!("cargo:rerun-if-changed=proto/zen_agent/skill_control.proto");
    Ok(())
}
