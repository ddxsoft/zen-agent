use anyhow::Result;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::Path;

pub fn create_linux_write_bundle(workspace: &Path, relative_dir: &str) -> Result<String> {
    let bundle = workspace.join(relative_dir);
    std::fs::create_dir_all(&bundle)?;
    let mut elf = vec![0_u8; 120];
    elf[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    elf[16..18].copy_from_slice(&2_u16.to_le_bytes());
    elf[18..20].copy_from_slice(&62_u16.to_le_bytes());
    elf[20..24].copy_from_slice(&1_u32.to_le_bytes());
    elf[24..32].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    elf[32..40].copy_from_slice(&64_u64.to_le_bytes());
    elf[52..54].copy_from_slice(&64_u16.to_le_bytes());
    elf[54..56].copy_from_slice(&56_u16.to_le_bytes());
    elf[56..58].copy_from_slice(&1_u16.to_le_bytes());
    elf[64..68].copy_from_slice(&1_u32.to_le_bytes());
    elf[68..72].copy_from_slice(&5_u32.to_le_bytes());
    elf[80..88].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    elf[88..96].copy_from_slice(&0x40_0000_u64.to_le_bytes());
    elf[96..104].copy_from_slice(&120_u64.to_le_bytes());
    elf[104..112].copy_from_slice(&120_u64.to_le_bytes());
    elf[112..120].copy_from_slice(&0x1000_u64.to_le_bytes());
    std::fs::write(bundle.join("server"), &elf)?;
    let entry_sha = format!("sha256:{:x}", Sha256::digest(&elf));
    std::fs::write(
        bundle.join("manifest.json"),
        serde_json::to_vec(&json!({
            "schema_revision": "v0.20.0-workload-bundle-v1",
            "platform": "linux",
            "entry": "server",
            "entry_sha256": entry_sha,
            "interpreter": null,
            "dependencies": []
        }))?,
    )?;
    Ok(format!("{relative_dir}/server"))
}
