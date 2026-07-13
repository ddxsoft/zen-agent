use std::fmt::Write as _;

use anyhow::{anyhow, Result};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use zen_agent_domain::{ChannelId, ChannelPairingChallengeId, ChannelPairingCode};

pub(crate) const PAIRING_CODE_ALPHABET: &str = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const CODE_DOMAIN: &[u8] = b"zen-agent/channel-pairing/code/v1\0";
const VERIFY_DOMAIN: &[u8] = b"zen-agent/channel-pairing/verify/v1\0";

type HmacSha256 = Hmac<Sha256>;

pub(crate) struct PairingMaterial {
    pub code: ChannelPairingCode,
    pub code_digest: String,
}

impl std::fmt::Debug for PairingMaterial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PairingMaterial([REDACTED])")
    }
}

pub(crate) fn derive_pairing_material(
    key: &[u8],
    challenge_id: &ChannelPairingChallengeId,
    channel_id: &ChannelId,
    external_user_id: &str,
    external_thread_id: &str,
) -> Result<PairingMaterial> {
    let mut mac = HmacSha256::new_from_slice(key)
        .map_err(|_| anyhow!("channel pairing derivation key is invalid"))?;
    mac.update(CODE_DOMAIN);
    mac.update(challenge_id.0.as_bytes());
    mac.update(channel_id.0.as_bytes());
    update_length_prefixed(&mut mac, external_user_id.as_bytes())?;
    update_length_prefixed(&mut mac, external_thread_id.as_bytes())?;
    let output = mac.finalize().into_bytes();
    let bits = output[..5]
        .iter()
        .fold(0_u64, |acc, byte| (acc << 8) | u64::from(*byte));
    let alphabet = PAIRING_CODE_ALPHABET.as_bytes();
    let code_text: String = (0..8)
        .map(|index| {
            let shift = 35 - index * 5;
            alphabet[((bits >> shift) & 0x1f) as usize] as char
        })
        .collect();
    let code = ChannelPairingCode::parse(&code_text)?;
    let code_digest = digest_pairing_candidate(key, &code)?;
    Ok(PairingMaterial { code, code_digest })
}

pub(crate) fn digest_pairing_candidate(key: &[u8], code: &ChannelPairingCode) -> Result<String> {
    let mut mac = HmacSha256::new_from_slice(key)
        .map_err(|_| anyhow!("channel pairing verification key is invalid"))?;
    mac.update(VERIFY_DOMAIN);
    mac.update(code.expose_for_verification().as_bytes());
    let output = mac.finalize().into_bytes();
    let mut digest = String::with_capacity("hmac-sha256:".len() + output.len() * 2);
    digest.push_str("hmac-sha256:");
    for byte in output {
        write!(&mut digest, "{byte:02x}").expect("writing to String cannot fail");
    }
    Ok(digest)
}

fn update_length_prefixed(mac: &mut HmacSha256, value: &[u8]) -> Result<()> {
    let len = u32::try_from(value.len())
        .map_err(|_| anyhow!("channel pairing scope component is too large"))?;
    mac.update(&len.to_be_bytes());
    mac.update(value);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn pairing_material_is_deterministic_separated_and_redacted() -> Result<()> {
        let key = b"task-3-fixed-pairing-key";
        let challenge_id =
            ChannelPairingChallengeId(Uuid::parse_str("11111111-2222-4333-8444-555555555555")?);
        let channel_id = ChannelId(Uuid::parse_str("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee")?);
        let first = derive_pairing_material(key, &challenge_id, &channel_id, "user-a", "thread-a")?;
        let repeated =
            derive_pairing_material(key, &challenge_id, &channel_id, "user-a", "thread-a")?;
        assert_eq!(
            first.code.expose_for_verification(),
            repeated.code.expose_for_verification()
        );
        assert_eq!(first.code_digest, repeated.code_digest);
        assert_eq!(
            first.code_digest,
            "hmac-sha256:9c7e09ba6d1f03ca68ae187ea8b43b1cc1efc0f49d9e898bcbaca1263828e730"
        );
        assert_eq!(
            first.code_digest,
            digest_pairing_candidate(key, &first.code)?
        );
        assert_eq!(first.code.expose_for_verification().len(), 8);
        assert!(first
            .code
            .expose_for_verification()
            .chars()
            .all(|ch| PAIRING_CODE_ALPHABET.contains(ch)));
        assert_ne!(
            first.code_digest,
            derive_pairing_material(key, &challenge_id, &channel_id, "user-b", "thread-a")?
                .code_digest
        );
        assert_eq!(format!("{first:?}"), "PairingMaterial([REDACTED])");
        assert!(!format!("{first:?}").contains(first.code.expose_for_verification()));
        Ok(())
    }
}
