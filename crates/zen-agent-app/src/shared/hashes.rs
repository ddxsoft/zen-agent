use sha2::{Digest, Sha256};

pub fn compute_channel_payload_hash(
    adapter_id: &str,
    external_message_id: &str,
    external_thread_id: &str,
    external_user_id: &str,
    text: &str,
    attachments_json: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(adapter_id.as_bytes());
    hasher.update(b"\n");
    hasher.update(external_message_id.as_bytes());
    hasher.update(b"\n");
    hasher.update(external_thread_id.as_bytes());
    hasher.update(b"\n");
    hasher.update(external_user_id.as_bytes());
    hasher.update(b"\n");
    hasher.update(text.as_bytes());
    hasher.update(b"\n");
    hasher.update(attachments_json.as_bytes());
    format!("sha256:{:x}", hasher.finalize())
}

pub fn compute_payload_hash(payload_json: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(payload_json.as_bytes());
    format!("sha256:{:x}", hasher.finalize())
}
