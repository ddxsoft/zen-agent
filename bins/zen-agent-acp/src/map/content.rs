use std::path::Path;

use agent_client_protocol::schema::v1::{ContentBlock, ResourceLink};
use url::Url;

use crate::{
    error::{BridgeError, BridgeErrorKind},
    zen_client::ZenSessionPort,
};

const MAX_BLOCKS: usize = 64;
const MAX_CONTENT_BYTES: usize = 256 * 1024;
const MAX_URI_BYTES: usize = 8 * 1024;

pub async fn map_content_blocks(
    blocks: &[ContentBlock],
    zen_session_id: &str,
    zen: &dyn ZenSessionPort,
) -> Result<String, BridgeError> {
    preflight(blocks)?;
    let mut output = String::new();
    for (index, block) in blocks.iter().enumerate() {
        if index > 0 {
            append_bounded(&mut output, "\n")?;
        }
        let rendered = match block {
            ContentBlock::Text(text) => text.text.clone(),
            ContentBlock::ResourceLink(link) => {
                render_resource_link(link, zen_session_id, zen).await?
            }
            _ => return Err(unsupported_content()),
        };
        append_bounded(&mut output, &rendered)?;
    }
    Ok(output)
}

fn preflight(blocks: &[ContentBlock]) -> Result<(), BridgeError> {
    if blocks.is_empty() {
        return Err(BridgeError::new(
            BridgeErrorKind::InvalidParams,
            "acp.content.empty",
        ));
    }
    if blocks.len() > MAX_BLOCKS {
        return Err(BridgeError::new(
            BridgeErrorKind::InvalidParams,
            "acp.content.too_many_blocks",
        ));
    }

    let mut total = 0_usize;
    for block in blocks {
        match block {
            ContentBlock::Text(text) => add_bytes(&mut total, text.text.len())?,
            ContentBlock::ResourceLink(link) => {
                if link.uri.len() > MAX_URI_BYTES {
                    return Err(BridgeError::new(
                        BridgeErrorKind::InvalidParams,
                        "acp.content.uri_too_large",
                    ));
                }
                validate_scalar(&link.name)?;
                if let Some(mime_type) = &link.mime_type {
                    validate_scalar(mime_type)?;
                }
                add_bytes(&mut total, link.name.len())?;
                add_bytes(&mut total, link.uri.len())?;
                add_bytes(&mut total, link.mime_type.as_ref().map_or(0, String::len))?;
            }
            _ => return Err(unsupported_content()),
        }
    }
    Ok(())
}

fn append_bounded(output: &mut String, value: &str) -> Result<(), BridgeError> {
    let final_len = output
        .len()
        .checked_add(value.len())
        .ok_or_else(content_too_large)?;
    if final_len > MAX_CONTENT_BYTES {
        return Err(content_too_large());
    }
    output.push_str(value);
    Ok(())
}

fn add_bytes(total: &mut usize, additional: usize) -> Result<(), BridgeError> {
    *total = total
        .checked_add(additional)
        .ok_or_else(content_too_large)?;
    if *total > MAX_CONTENT_BYTES {
        return Err(content_too_large());
    }
    Ok(())
}

fn validate_scalar(value: &str) -> Result<(), BridgeError> {
    if value.contains(['\r', '\n']) {
        return Err(BridgeError::new(
            BridgeErrorKind::InvalidParams,
            "acp.content.metadata_invalid",
        ));
    }
    Ok(())
}

async fn render_resource_link(
    link: &ResourceLink,
    zen_session_id: &str,
    zen: &dyn ZenSessionPort,
) -> Result<String, BridgeError> {
    let parsed = Url::parse(&link.uri)
        .map_err(|_| BridgeError::new(BridgeErrorKind::InvalidParams, "acp.content.uri_invalid"))?;
    let uri = if parsed.scheme() == "file" {
        if parsed.host_str().is_some_and(|host| !host.is_empty()) {
            return Err(BridgeError::new(
                BridgeErrorKind::UnsupportedContent,
                "acp.content.remote_file_uri.unsupported",
            ));
        }
        let candidate = parsed.to_file_path().map_err(|()| {
            BridgeError::new(
                BridgeErrorKind::UnsupportedContent,
                "acp.content.file_uri.invalid",
            )
        })?;
        if !candidate.is_absolute() || is_windows_device_path(&candidate) {
            return Err(BridgeError::new(
                BridgeErrorKind::UnsupportedContent,
                "acp.content.file_uri.invalid",
            ));
        }
        let validated = zen
            .validate_session_resource_path(zen_session_id, candidate)
            .await?;
        canonical_file_uri(&validated.canonical_path)?
    } else {
        link.uri.clone()
    };

    let mut output = format!("[ACP resource link]\nname: {}\nuri: {}", link.name, uri);
    if let Some(mime_type) = &link.mime_type {
        output.push_str("\nmime: ");
        output.push_str(mime_type);
    }
    output.push_str("\n[/ACP resource link]");
    Ok(output)
}

fn canonical_file_uri(path: &Path) -> Result<String, BridgeError> {
    Url::from_file_path(path)
        .map(String::from)
        .map_err(|()| BridgeError::new(BridgeErrorKind::Internal, "zen.resource_path.invalid"))
}

fn is_windows_device_path(path: &Path) -> bool {
    let value = path.to_string_lossy();
    value.starts_with(r"\\?\") || value.starts_with(r"\\.\")
}

fn content_too_large() -> BridgeError {
    BridgeError::new(BridgeErrorKind::InvalidParams, "acp.content.too_large")
}

fn unsupported_content() -> BridgeError {
    BridgeError::new(
        BridgeErrorKind::UnsupportedContent,
        "acp.content.type.unsupported",
    )
}
